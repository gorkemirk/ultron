//! The gate every tool call goes through, whoever makes it: the text agent, live voice or a
//! bridged agent.
//!
//! In this order: judge the call, ask the user when the rules say so (only their real mouse or
//! keyboard can agree), get our own windows out of the way, run it, write it into the audit log.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use ultron_agent::{ConfirmationBroker, Verdict, verdict};
use ultron_core::chat::{AuditDecision, AuditEntry, SafetyTier, ToolTrace, ToolTraceStatus};
use ultron_core::paths;
use ultron_providers::{CancellationToken, ToolCall, ToolDecl};
use ultron_store::AppStore;
use ultron_tools::{
    Assessment, EncodedImage, ImageBudget, ToolExecution, Toolbox, belongs_to_app, catalog,
    uses_screen, watch,
};

use crate::brain::BrainState;
use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError};
use crate::overlay::stage;
use crate::{app_tools, orb, overlay, panel, settings};

pub const CONFIRMATION_REQUEST_EVENT: &str = "confirmation:request";
pub const CONFIRMATION_CLEAR_EVENT: &str = "confirmation:clear";
pub const TOOL_TRACE_EVENT: &str = "conversation:tool";
/// Payload: one line about what Ultron is doing right now. Sent to the stage.
pub const ACTION_EVENT: &str = "stage:action";

/// How long a confirmation stays on the screen.
const CONFIRM_TIME: Duration = Duration::from_secs(75);
/// How fresh the click on "allow" has to be when it arrives here.
const CLICK_AGE: Duration = Duration::from_millis(2500);
/// Windows needs a moment to paint what was below the panel.
const REPAINT: Duration = Duration::from_millis(160);
/// Our windows come back this long after the last look when no turn is running (voice).
const COME_BACK_AFTER: Duration = Duration::from_secs(6);

#[derive(Clone, Serialize)]
struct ToolTracePayload {
    message_id: String,
    trace: ToolTrace,
}

pub struct AgentState {
    toolbox: Arc<Toolbox>,
    broker: ConfirmationBroker,
    /// Cancelled by an emergency stop, then replaced.
    stop: Mutex<CancellationToken>,
    /// There is one mouse, one keyboard and one front window: actions wait for each other.
    hands: tokio::sync::Mutex<()>,
    /// Turns and tool calls going on.
    working: AtomicUsize,
    screen_uses: AtomicU64,
}

/// One tool call and the circumstances it is made in.
pub struct Call<'a> {
    /// The message of the conversation it belongs to.
    pub message_id: &'a str,
    pub call: &'a ToolCall,
    /// This turn has read content somebody else wrote.
    pub tainted: bool,
    pub budget: ImageBudget,
    pub cancel: &'a CancellationToken,
}

pub struct Outcome {
    pub trace: ToolTrace,
    /// For the model.
    pub text: String,
    pub image: Option<EncodedImage>,
    pub failed: bool,
    pub tainted: bool,
}

/// Counts as "working" while it exists: the orb stays on the screen.
pub struct Working(AppHandle);

impl Working {
    pub fn start(app: &AppHandle) -> Self {
        app.state::<AgentState>()
            .working
            .fetch_add(1, Ordering::SeqCst);
        Working(app.clone())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let agent = self.0.state::<AgentState>();
        if agent.working.fetch_sub(1, Ordering::SeqCst) == 1 {
            overlay::release(&self.0);
        }
    }
}

pub fn init(app: &AppHandle) {
    let toolbox = Arc::new(Toolbox::new(paths::data_dir().join("browser-profile")));
    app.manage(AgentState {
        toolbox,
        broker: ConfirmationBroker::default(),
        stop: Mutex::new(CancellationToken::new()),
        hands: tokio::sync::Mutex::new(()),
        working: AtomicUsize::new(0),
        screen_uses: AtomicU64::new(0),
    });
    let handle = app.clone();
    watch::on_double_escape(move || emergency_stop(&handle));
}

pub fn is_working(app: &AppHandle) -> bool {
    app.try_state::<AgentState>()
        .is_some_and(|agent| agent.working.load(Ordering::SeqCst) > 0)
}

/// Ends when the user stops everything; a turn hangs its own token below it.
pub fn stop_token(app: &AppHandle) -> CancellationToken {
    app.state::<AgentState>()
        .stop
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .child_token()
}

/// The tools as the text models get them.
pub fn declarations() -> Vec<ToolDecl> {
    catalog()
        .into_iter()
        .map(|spec| ToolDecl {
            name: spec.name.to_owned(),
            description: spec.description.to_owned(),
            parameters: spec.parameters,
        })
        .collect()
}

struct Reporter<'a> {
    app: &'a AppHandle,
    message_id: &'a str,
    call: &'a ToolCall,
    summary: String,
}

impl Reporter<'_> {
    fn trace(&self, status: ToolTraceStatus, preview: Option<String>) -> ToolTrace {
        let trace = ToolTrace {
            id: self.call.id.clone(),
            name: self.call.name.clone(),
            summary: self.summary.clone(),
            status,
            output_preview: preview,
        };
        ipc::emit_to(
            self.app,
            panel::LABEL,
            TOOL_TRACE_EVENT,
            ToolTracePayload {
                message_id: self.message_id.to_owned(),
                trace: trace.clone(),
            },
        );
        trace
    }

    fn refused(&self, text: String) -> Outcome {
        Outcome {
            trace: self.trace(ToolTraceStatus::Denied, Some(text.clone())),
            text,
            image: None,
            failed: true,
            tainted: false,
        }
    }

    fn audit(&self, tier: SafetyTier, tainted: bool, decision: AuditDecision) {
        // Judged as reading only: nothing to account for.
        if tier == SafetyTier::T0 {
            return;
        }
        let entry = AuditEntry {
            timestamp_ms: AppStore::now_ms(),
            tool_name: self.call.name.clone(),
            tier,
            tainted,
            decision,
            summary: self.summary.clone(),
        };
        if let Err(error) = self.app.state::<BrainState>().store.record_audit(&entry) {
            tracing::warn!(%error, "the audit log could not be written");
        }
    }
}

const STOPPED: &str = "The user stopped this. Do not go on with it.";

/// Carries out one tool call, or explains to the model why not.
pub async fn run(app: &AppHandle, request: Call<'_>) -> Outcome {
    let agent = app.state::<AgentState>();
    let name = request.call.name.as_str();
    let args = &request.call.arguments;
    let _working = Working::start(app);
    let mut report = Reporter {
        app,
        message_id: request.message_id,
        call: request.call,
        summary: name.to_owned(),
    };

    // Judging a click means looking up what is under it, so nothing may move in between.
    let mut hands = None;
    if uses_screen(name) {
        hands = Some(agent.hands.lock().await);
    }
    if request.cancel.is_cancelled() {
        return report.refused(STOPPED.to_owned());
    }

    let judged = {
        let toolbox = agent.toolbox.clone();
        let (name, args) = (name.to_owned(), args.clone());
        let language = settings::language(app);
        tauri::async_runtime::spawn_blocking(move || toolbox.assess(&name, &args, language)).await
    };
    let Assessment {
        tier,
        deny,
        summary,
        details,
    } = match judged {
        Ok(assessment) => assessment,
        Err(error) => {
            tracing::error!(%error, tool = name, "judging a tool call failed");
            return report.refused("This call could not be judged and was not run.".to_owned());
        }
    };
    report.summary = summary;
    if hands.is_none() && tier >= SafetyTier::T1 && !belongs_to_app(name) {
        hands = Some(agent.hands.lock().await);
        if request.cancel.is_cancelled() {
            return report.refused(STOPPED.to_owned());
        }
    }

    let ask_after_foreign = settings::current(app).safety.confirm_t2_when_tainted;
    let decision = match verdict(tier, deny, request.tainted, ask_after_foreign) {
        Verdict::Deny(reason) => {
            report.audit(tier, request.tainted, AuditDecision::BlockedByPolicy);
            return report.refused(format!("Not allowed: {reason}"));
        }
        Verdict::Allow => AuditDecision::Allowed,
        Verdict::Ask => {
            report.trace(ToolTraceStatus::WaitingConfirm, None);
            let question = Question {
                tool: name,
                tier,
                summary: report.summary.clone(),
                details,
                tainted: request.tainted,
            };
            if !confirm(app, question, request.cancel).await {
                report.audit(tier, request.tainted, AuditDecision::DeniedByUser);
                return report.refused(
                    "The user did not agree to this. Do not try to reach it another way; ask \
                     them what they want instead."
                        .to_owned(),
                );
            }
            AuditDecision::ConfirmedByUser
        }
    };

    report.trace(ToolTraceStatus::Running, None);
    ipc::emit_to(app, stage::LABEL, ACTION_EVENT, report.summary.clone());
    orb::update_activity(app, |a| a.acting = true);
    if uses_screen(name) {
        step_aside(app).await;
    }

    let work = async {
        if belongs_to_app(name) {
            app_tools::run(app, name, args).await
        } else {
            agent.toolbox.run(name, args, request.budget).await
        }
    };
    let result = tokio::select! {
        result = work => result,
        () = request.cancel.cancelled() => Err(STOPPED.to_owned()),
    };

    orb::update_activity(app, |a| a.acting = false);
    if uses_screen(name) {
        come_back_later(app);
    }
    drop(hands);
    report.audit(tier, request.tainted, decision);

    match result {
        Ok(ToolExecution {
            text,
            image,
            tainted,
        }) => {
            let preview = text.chars().take(160).collect();
            Outcome {
                trace: report.trace(ToolTraceStatus::Done, Some(preview)),
                text,
                image,
                failed: false,
                tainted,
            }
        }
        Err(error) => {
            // The message may quote a file or a page.
            tracing::warn!(tool = name, "a tool call failed");
            tracing::debug!(tool = name, %error, "why it failed");
            Outcome {
                trace: report.trace(ToolTraceStatus::Failed, Some(error.clone())),
                text: error,
                image: None,
                failed: true,
                tainted: false,
            }
        }
    }
}

/// What the user is asked.
pub struct Question<'a> {
    pub tool: &'a str,
    pub tier: SafetyTier,
    pub summary: String,
    pub details: String,
    pub tainted: bool,
}

/// Shows a confirmation in the panel and waits for the answer.
pub async fn confirm(app: &AppHandle, question: Question<'_>, cancel: &CancellationToken) -> bool {
    let agent = app.state::<AgentState>();
    // Watch before the card appears: the click on it is what counts.
    let watching =
        tauri::async_runtime::spawn_blocking(|| watch::arm(CONFIRM_TIME + Duration::from_secs(5)))
            .await
            .unwrap_or(false);
    if !watching {
        tracing::warn!("nobody can confirm right now: the input watch did not start");
        return false;
    }

    let (request, answer) = agent.broker.ask(
        question.tool,
        question.tier,
        question.summary,
        question.details,
        question.tainted,
    );
    let id = request.id.clone();
    orb::update_activity(app, |a| a.confirm = true);
    show_panel(app);
    ipc::emit_to(app, panel::LABEL, CONFIRMATION_REQUEST_EVENT, request);

    let approved = tokio::select! {
        answer = answer => answer.unwrap_or(false),
        () = tokio::time::sleep(CONFIRM_TIME) => false,
        () = cancel.cancelled() => false,
    };
    agent.broker.forget(&id);
    orb::update_activity(app, |a| a.confirm = false);
    ipc::emit_to(app, panel::LABEL, CONFIRMATION_CLEAR_EVENT, id);
    if approved {
        agent.toolbox.screen.excuse_user_activity();
    }
    approved
}

/// Opens the panel from any thread.
pub fn show_panel(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || panel::show(&handle)) {
        tracing::warn!(%error, "the panel could not be opened");
    }
}

async fn step_aside(app: &AppHandle) {
    app.state::<AgentState>()
        .screen_uses
        .fetch_add(1, Ordering::SeqCst);
    overlay::set_hit_aside(app, true);
    if panel::set_aside(app, true) {
        tokio::time::sleep(REPAINT).await;
    }
}

/// Puts our windows back where they were.
fn come_back(app: &AppHandle) {
    overlay::set_hit_aside(app, false);
    panel::set_aside(app, false);
}

/// A turn brings the windows back at its end. Live voice has no such end.
fn come_back_later(app: &AppHandle) {
    let uses = app.state::<AgentState>().screen_uses.load(Ordering::SeqCst);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(COME_BACK_AFTER).await;
        let agent = handle.state::<AgentState>();
        let newest = agent.screen_uses.load(Ordering::SeqCst) == uses;
        if newest && agent.working.load(Ordering::SeqCst) == 0 {
            come_back(&handle);
        }
    });
}

/// Called at the end of a task: windows back, last look forgotten.
pub fn finish(app: &AppHandle) {
    come_back(app);
    app.state::<AgentState>().toolbox.screen.forget();
    ipc::emit_to(app, stage::LABEL, ACTION_EVENT, None::<String>);
}

/// Escape twice, or the stop button: everything that is going on ends, nothing is agreed to.
pub fn emergency_stop(app: &AppHandle) {
    tracing::warn!("everything stopped by the user");
    let agent = app.state::<AgentState>();
    let running = std::mem::take(&mut *agent.stop.lock().unwrap_or_else(PoisonError::into_inner));
    running.cancel();
    agent.broker.deny_all();
    orb::update_activity(app, |a| {
        a.thinking = false;
        a.acting = false;
        a.confirm = false;
    });
    finish(app);
    crate::voice::caption(app, i18n::text(settings::language(app), Text::Stopped));
}

/// Panel command: the answer to a confirmation. A yes counts only if a real click or key press
/// on the panel just happened: a click the assistant made itself cannot agree to anything.
#[tauri::command]
pub async fn confirmation_respond(
    window: WebviewWindow,
    app: AppHandle,
    id: String,
    approved: bool,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::ConfirmationRespond)?;
    if approved {
        let real = panel::on_screen(&app)
            .is_some_and(|(area, front)| watch::physically_confirmed(area, front, CLICK_AGE));
        if !real {
            tracing::warn!("a confirmation without real mouse or keyboard input was refused");
            return Err(IpcError::forbidden(
                "only a real click or key press can confirm this",
            ));
        }
    }
    if app.state::<AgentState>().broker.answer(&id, approved) {
        Ok(())
    } else {
        Err(IpcError::invalid("this question is no longer open"))
    }
}

/// Stops everything. Any window.
#[tauri::command]
pub async fn agent_emergency_stop(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::AgentEmergencyStop)?;
    emergency_stop(&app);
    Ok(())
}
