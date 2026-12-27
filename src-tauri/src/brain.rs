//! The conversation and the turns in it: pick a model, let it work with the tools until it is
//! done, move on to another model when one fails.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use ultron_agent::{LoopGuard, Pace, Repeat, prune_images};
use ultron_core::chat::{
    ChatMessage, Citation, Conversation, ConversationSummary, MessageRole, ToolTrace, UsageRecord,
    UsageSummary,
};
use ultron_core::models::{ModelRole, ModelsRegistry, ProviderId};
use ultron_core::paths;
use ultron_core::settings::{ProviderPrefs, UiLanguage};
use ultron_providers::{
    AnthropicClient, BrainMessage, BrainRequest, CancellationToken, Continuation, Effort,
    GeminiClient, ImageAttachment, OpenAiAccess, OpenAiClient, ProviderError, ProviderEvent,
    StopReason, TurnOutput, TurnUsage,
};
use ultron_store::{AppStore, SearchHit, SecretStore};
use ultron_tools::{ImageBudget, system, uses_screen};
use uuid::Uuid;

use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError, IpcErrorCode};
use crate::prompts::{self, Style};
use crate::{accounts, agent, bridge, orb, panel, settings};

pub const STREAM_START_EVENT: &str = "conversation:start";
pub const STREAM_DELTA_EVENT: &str = "conversation:delta";
pub const STREAM_CITATIONS_EVENT: &str = "conversation:citations";
pub const STREAM_DONE_EVENT: &str = "conversation:done";
pub const STREAM_ERROR_EVENT: &str = "conversation:error";

/// How much of the conversation goes with a request.
const HISTORY_MESSAGES: usize = 24;
const HISTORY_CHARS: usize = 20_000;
const HISTORY_MESSAGE_CHARS: usize = 3_000;

#[derive(Clone, Serialize)]
pub struct StreamStartPayload {
    pub conversation_id: String,
    pub message_id: String,
    pub provider: ProviderId,
    pub model: String,
}

#[derive(Clone, Serialize)]
pub struct StreamDeltaPayload {
    pub message_id: String,
    pub delta: String,
}

#[derive(Clone, Serialize)]
pub struct StreamCitationsPayload {
    pub message_id: String,
    pub citations: Vec<Citation>,
}

#[derive(Clone, Serialize)]
pub struct StreamDonePayload {
    pub message_id: String,
    pub message: ChatMessage,
}

#[derive(Clone, Serialize)]
pub struct StreamErrorPayload {
    pub message_id: String,
    pub message: String,
}

#[derive(Clone, Serialize)]
pub struct HistoryPayload {
    pub current: Conversation,
    pub recent: Vec<ConversationSummary>,
}

pub struct BrainState {
    pub secrets: SecretStore,
    pub store: AppStore,
    pub registry: ModelsRegistry,
    pub gemini: GeminiClient,
    pub openai: OpenAiClient,
    pub anthropic: AnthropicClient,
    pub chatgpt: accounts::ChatGpt,
    conversation: Mutex<Conversation>,
    /// The turn going on: its message and what ends it.
    running: Mutex<Option<(String, CancellationToken)>>,
}

impl BrainState {
    pub fn load() -> Self {
        let dir = paths::data_dir();
        let store = AppStore::in_dir(dir.clone());
        let conversation = store
            .list_conversations(1)
            .ok()
            .and_then(|list| list.into_iter().next())
            .and_then(|summary| store.load_conversation(&summary.id).ok().flatten())
            .unwrap_or_else(|| store.new_conversation());
        Self {
            secrets: SecretStore::new(dir.clone()),
            registry: ModelsRegistry::load_from_dir(&dir),
            store,
            gemini: GeminiClient::new(),
            openai: OpenAiClient::new(),
            anthropic: AnthropicClient::new(),
            chatgpt: accounts::ChatGpt::default(),
            conversation: Mutex::new(conversation),
            running: Mutex::new(None),
        }
    }

    fn conversation(&self) -> std::sync::MutexGuard<'_, Conversation> {
        self.conversation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn conversation_id(&self) -> String {
        self.conversation().id.clone()
    }

    /// Adds a message to the conversation and saves it.
    pub fn append(&self, message: ChatMessage) {
        let mut conversation = self.conversation();
        if let Err(error) = self.store.append_message(&mut conversation, message) {
            tracing::warn!(%error, "a message could not be saved");
        }
    }

    fn running(&self) -> std::sync::MutexGuard<'_, Option<(String, CancellationToken)>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new turn ends the one before it.
    fn begin(&self, id: &str, cancel: &CancellationToken) {
        let previous = self.running().replace((id.to_owned(), cancel.clone()));
        if let Some((_, previous)) = previous {
            previous.cancel();
        }
    }

    /// Whether `id` was still the current turn.
    fn end(&self, id: &str) -> bool {
        let mut running = self.running();
        let current = running.as_ref().is_some_and(|(running, _)| running == id);
        if current {
            *running = None;
        }
        current
    }

    pub fn cancel_turn(&self) {
        if let Some((_, cancel)) = self.running().as_ref() {
            cancel.cancel();
        }
    }
}

pub fn init(app: &AppHandle) {
    app.manage(BrainState::load());
}

/// Puts a finished message into the conversation and the panel.
pub fn post(app: &AppHandle, message: ChatMessage) {
    app.state::<BrainState>().append(message.clone());
    ipc::emit_to(
        app,
        panel::LABEL,
        STREAM_DONE_EVENT,
        StreamDonePayload {
            message_id: message.id.clone(),
            message,
        },
    );
}

// ---- Who answers ----

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    provider: ProviderId,
    model: String,
}

/// The model the user picked, then the others of the same account, then the other accounts.
/// Models that cost more than what was picked for hard work are never chosen on their own.
fn line_up(
    prefs: &ProviderPrefs,
    registry: &ModelsRegistry,
    connected: &[ProviderId],
) -> Vec<Candidate> {
    let mut providers = vec![prefs.active_brain];
    providers.extend(
        [
            ProviderId::Gemini,
            ProviderId::ChatGptPlan,
            ProviderId::OpenAi,
            ProviderId::Anthropic,
            ProviderId::Antigravity,
        ]
        .into_iter()
        .filter(|provider| *provider != prefs.active_brain),
    );
    let mut line: Vec<Candidate> = Vec::new();
    for provider in providers {
        if !connected.contains(&provider) {
            continue;
        }
        let (family, picked) = match provider {
            ProviderId::Gemini => (Some(provider), prefs.gemini_model.as_str()),
            ProviderId::OpenAi | ProviderId::ChatGptPlan => {
                (Some(ProviderId::OpenAi), prefs.openai_model.as_str())
            }
            ProviderId::Anthropic => (Some(provider), prefs.anthropic_model.as_str()),
            ProviderId::Antigravity => (None, "antigravity"),
            ProviderId::ClaudeCode => (None, "claude-code"),
        };
        let mut models = vec![picked.to_owned()];
        if let Some(family) = family {
            models.extend(
                registry
                    .for_provider(family)
                    .into_iter()
                    .filter(|spec| matches!(spec.role, ModelRole::Agent | ModelRole::Fast))
                    .map(|spec| spec.id.clone()),
            );
        }
        for model in models {
            let candidate = Candidate { provider, model };
            if !line.contains(&candidate) {
                line.push(candidate);
            }
        }
    }
    line
}

fn candidates(app: &AppHandle) -> Vec<Candidate> {
    let brain = app.state::<BrainState>();
    line_up(
        &settings::current(app).providers,
        &brain.registry,
        &accounts::connected(&brain),
    )
}

/// Whether anybody could answer.
pub fn is_connected(app: &AppHandle) -> bool {
    !candidates(app).is_empty()
}

// ---- A turn ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Written in the panel.
    Typed,
    /// Said aloud; the answer is read out by the local voice.
    Spoken,
    /// Handed over by a live voice session, which reports the result itself.
    Delegated,
}

struct Turn {
    id: String,
    kind: Kind,
    text: String,
    history: Vec<BrainMessage>,
    line: Vec<Candidate>,
    cancel: CancellationToken,
}

fn user_message(text: &str) -> ChatMessage {
    ChatMessage {
        role: MessageRole::User,
        ..crate::app_tools::note(text.to_owned())
    }
}

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_owned()
    } else {
        text.chars().take(limit).chain(['…']).collect()
    }
}

/// The latest part of a conversation, beginning with something the user said.
fn recent_history(messages: &[ChatMessage]) -> Vec<BrainMessage> {
    let mut left = HISTORY_CHARS;
    let mut recent: Vec<BrainMessage> = Vec::new();
    for message in messages.iter().rev().take(HISTORY_MESSAGES) {
        let text = clip(message.text.trim(), HISTORY_MESSAGE_CHARS);
        if text.is_empty() {
            continue;
        }
        let Some(rest) = left.checked_sub(text.len()) else {
            break;
        };
        left = rest;
        match message.role {
            MessageRole::User => recent.push(BrainMessage::user(text, Vec::new())),
            MessageRole::Assistant => recent.push(BrainMessage::assistant(text)),
            MessageRole::System | MessageRole::Tool => {}
        }
    }
    while recent
        .last()
        .is_some_and(|message| message.role != MessageRole::User)
    {
        recent.pop();
    }
    recent.reverse();
    recent
}

/// The last exchanges in a few lines, for a live voice session that starts fresh.
pub fn recap(app: &AppHandle) -> String {
    let brain = app.state::<BrainState>();
    let conversation = brain.conversation();
    // An old conversation is not what the user is talking about now.
    if AppStore::now_ms() - conversation.updated_ms > 30 * 60_000 {
        return String::new();
    }
    let lines: Vec<String> = recent_history(&conversation.messages)
        .iter()
        .rev()
        .take(6)
        .rev()
        .map(|message| {
            let who = match message.role {
                MessageRole::User => "User",
                _ => "You",
            };
            format!("{who}: {}", clip(&message.text.replace('\n', " "), 300))
        })
        .collect();
    lines.join("\n")
}

fn prepare(app: &AppHandle, text: &str, kind: Kind) -> Result<(ChatMessage, Turn), IpcError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(IpcError::invalid("the message is empty"));
    }
    let brain = app.state::<BrainState>();
    let line = candidates(app);
    if line.is_empty() {
        return Err(IpcError::not_connected("no AI account is connected yet"));
    }
    let limit = settings::current(app).providers.daily_spend_limit_usd;
    if limit > 0.0
        && brain
            .store
            .usage_summary(limit, system::utc_offset_ms())
            .is_ok_and(|usage| usage.today_usd >= limit)
    {
        return Err(IpcError::new(
            IpcErrorCode::Unavailable,
            i18n::text(settings::language(app), Text::SpendLimit)
                .replace("{limit}", &format!("{limit:.2}")),
        ));
    }

    let history = recent_history(&brain.conversation().messages);
    let message = user_message(text);
    if kind != Kind::Delegated {
        brain.append(message.clone());
    }
    let turn = Turn {
        id: Uuid::new_v4().to_string(),
        kind,
        text: text.to_owned(),
        history,
        line,
        cancel: agent::stop_token(app),
    };
    brain.begin(&turn.id, &turn.cancel);
    Ok((message, turn))
}

/// Starts answering what was written in the panel. Returns the user's message as it was saved.
pub fn send_user_message(app: &AppHandle, text: &str) -> Result<ChatMessage, IpcError> {
    let (message, turn) = prepare(app, text, Kind::Typed)?;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = run_turn(&app, turn).await;
    });
    Ok(message)
}

/// Answers something that was said, or does a delegated task. Returns what to say.
pub async fn answer(app: &AppHandle, text: &str, kind: Kind) -> Result<String, String> {
    let (message, turn) = prepare(app, text, kind).map_err(|error| match error.code {
        IpcErrorCode::NotConnected => i18n::text(settings::language(app), Text::NotConnected),
        _ => error.message,
    })?;
    if kind == Kind::Spoken {
        ipc::emit_to(
            app,
            panel::LABEL,
            STREAM_DONE_EVENT,
            StreamDonePayload {
                message_id: message.id.clone(),
                message,
            },
        );
    }
    run_turn(app, turn).await
}

/// What reached the panel so far.
struct Answer<'a> {
    app: &'a AppHandle,
    id: &'a str,
    text: String,
    citations: Vec<Citation>,
    tools: Vec<ToolTrace>,
    /// Where the current step begins in `text`.
    step: usize,
}

impl Answer<'_> {
    fn begin_step(&mut self) {
        self.step = self.text.len();
    }

    fn step_text(&self) -> &str {
        self.text[self.step..].trim()
    }

    fn write(&mut self, delta: &str) {
        let mut delta = delta.to_owned();
        if self.text.len() == self.step && self.step > 0 {
            // What a model says between two tools is a paragraph of its own.
            delta.insert_str(0, "\n\n");
        }
        self.text.push_str(&delta);
        ipc::emit_to(
            self.app,
            panel::LABEL,
            STREAM_DELTA_EVENT,
            StreamDeltaPayload {
                message_id: self.id.to_owned(),
                delta,
            },
        );
    }

    fn cite(&mut self, citation: Citation) {
        if self.citations.iter().any(|known| known.url == citation.url) {
            return;
        }
        self.citations.push(citation);
        ipc::emit_to(
            self.app,
            panel::LABEL,
            STREAM_CITATIONS_EVENT,
            StreamCitationsPayload {
                message_id: self.id.to_owned(),
                citations: self.citations.clone(),
            },
        );
    }
}

/// Says what went wrong in words that help the user.
pub fn explain(language: UiLanguage, error: &ProviderError) -> String {
    let key = match error {
        ProviderError::Network(_) => Text::ErrorOffline,
        ProviderError::RateLimit(_) => Text::ErrorLimit,
        ProviderError::Auth(_) => Text::ErrorSignIn,
        ProviderError::Cancelled => Text::Stopped,
        ProviderError::Api { .. } | ProviderError::Protocol(_) => Text::ErrorProvider,
    };
    let text = i18n::text(language, key);
    match error {
        ProviderError::Api { message, .. } if !message.trim().is_empty() => {
            format!("{text} ({})", clip(message.trim(), 200))
        }
        _ => text,
    }
}

async fn run_turn(app: &AppHandle, turn: Turn) -> Result<String, String> {
    let brain = app.state::<BrainState>();
    let working = agent::Working::start(app);
    let first = &turn.line[0];
    ipc::emit_to(
        app,
        panel::LABEL,
        STREAM_START_EVENT,
        StreamStartPayload {
            conversation_id: brain.conversation_id(),
            message_id: turn.id.clone(),
            provider: first.provider,
            model: first.model.clone(),
        },
    );
    orb::update_activity(app, |a| a.thinking = true);

    let mut answer = Answer {
        app,
        id: &turn.id,
        text: String::new(),
        citations: Vec::new(),
        tools: Vec::new(),
        step: 0,
    };
    let (used, result) = work(app, &turn, &mut answer).await;

    let last_step = answer.step_text().to_owned();
    let Answer {
        text,
        citations,
        tools,
        ..
    } = answer;
    let was_current = brain.end(&turn.id);
    agent::finish(app);
    if was_current {
        orb::update_activity(app, |a| a.thinking = false);
    }
    drop(working);

    let language = settings::language(app);
    let mut message = ChatMessage {
        id: turn.id.clone(),
        text: text.trim().to_owned(),
        citations,
        tools,
        provider: Some(used.provider),
        model: Some(used.model),
        ..crate::app_tools::note(String::new())
    };
    let outcome = match result {
        Ok(()) => Ok(last_step),
        Err(error) => {
            let reason = explain(language, &error);
            if !matches!(error, ProviderError::Cancelled) {
                tracing::warn!(%error, "a turn failed");
                orb::flash_error(app);
            }
            if message.text.is_empty() && message.tools.is_empty() {
                // Nothing worth keeping.
                ipc::emit_to(
                    app,
                    panel::LABEL,
                    STREAM_ERROR_EVENT,
                    StreamErrorPayload {
                        message_id: turn.id,
                        message: reason.clone(),
                    },
                );
                return Err(reason);
            }
            message.text = format!("{}\n\n_{reason}_", message.text).trim().to_owned();
            Err(reason)
        }
    };
    post(app, message);
    outcome
}

/// Lets the models work until the task is done. Returns who worked last.
async fn work(
    app: &AppHandle,
    turn: &Turn,
    answer: &mut Answer<'_>,
) -> (Candidate, Result<(), ProviderError>) {
    let brain = app.state::<BrainState>();
    let style = match turn.kind {
        Kind::Spoken => Style::Spoken,
        Kind::Typed | Kind::Delegated => Style::Written,
    };
    let instructions = prompts::system(app, style);
    let context = tauri::async_runtime::spawn_blocking(prompts::context)
        .await
        .unwrap_or_default();
    let tools = agent::declarations();
    let mut messages = turn.history.clone();
    messages.push(BrainMessage::user(
        format!("{}\n\n{context}", turn.text),
        Vec::new(),
    ));

    let mut line = turn.line.clone();
    let mut at = 0;
    let mut continues: Option<Continuation> = None;
    let mut effort = match turn.kind {
        Kind::Typed | Kind::Spoken => Effort::Low,
        Kind::Delegated => Effort::Medium,
    };
    let mut guard = LoopGuard::default();
    let mut tainted = false;
    let mut usage: HashMap<String, (Candidate, TurnUsage)> = HashMap::new();

    let result = 'turn: loop {
        if turn.cancel.is_cancelled() {
            break Err(ProviderError::Cancelled);
        }
        match guard.next_step() {
            Pace::Fine => {}
            Pace::Wrap(left) => {
                if let Some(last) = messages.last_mut().filter(|m| m.role == MessageRole::Tool) {
                    last.text.push_str(&format!(
                        "\n(Only {left} more steps are possible. Finish now and tell the user \
                         what is done and what is left.)"
                    ));
                }
            }
            Pace::Over => {
                answer.begin_step();
                answer.write(&i18n::text(settings::language(app), Text::TooManySteps));
                break Ok(());
            }
        }

        // Another model answers when one fails before it said anything.
        let output = loop {
            let candidate = &line[at];
            if matches!(
                candidate.provider,
                ProviderId::Antigravity | ProviderId::ClaudeCode
            ) {
                answer.begin_step();
                let result = bridge::run_turn(
                    app,
                    candidate.provider,
                    bridge::Task {
                        message_id: &turn.id,
                        instructions: &instructions,
                        messages: &messages,
                        cancel: &turn.cancel,
                    },
                    |event| match event {
                        bridge::Event::Text(delta) => answer.write(&delta),
                        bridge::Event::Tool(trace) => answer.tools.push(trace),
                    },
                )
                .await;
                break 'turn result;
            }

            if candidate.provider != ProviderId::Anthropic {
                prune_images(&mut messages);
            }
            let request = BrainRequest {
                model: candidate.model.clone(),
                system_instruction: instructions.clone(),
                messages: messages.clone(),
                tools: tools.clone(),
                enable_search: false,
                effort: Some(effort),
                continues: continues
                    .clone()
                    .filter(|_| candidate.provider == ProviderId::Gemini),
            };
            answer.begin_step();
            let result = stream(app, candidate, request, &turn.cancel, |event| match event {
                ProviderEvent::Text(delta) => answer.write(&delta),
                ProviderEvent::Citation(citation) => answer.cite(citation),
                ProviderEvent::Thought(_) => {}
            })
            .await;
            match result {
                Ok(output) => break output,
                Err(error)
                    if error.worth_another_model()
                        && answer.step_text().is_empty()
                        && at + 1 < line.len() =>
                {
                    at += 1;
                    continues = None;
                    tracing::warn!(
                        %error,
                        failed = %candidate.model,
                        next = %line[at].model,
                        "a model failed, another one goes on"
                    );
                }
                Err(error) => break 'turn Err(error),
            }
        };

        let candidate = line[at].clone();
        let spent = &mut usage
            .entry(format!("{:?}/{}", candidate.provider, candidate.model))
            .or_insert_with(|| (candidate.clone(), TurnUsage::default()))
            .1;
        spent.input_tokens += output.usage.input_tokens;
        spent.output_tokens += output.usage.output_tokens;

        messages.push(BrainMessage::from_turn(&output));
        continues = output.interaction_id.clone().map(|id| Continuation {
            interaction_id: id,
            known_messages: messages.len(),
        });
        match output.stop {
            StopReason::Paused => continue,
            StopReason::Refused if output.text.trim().is_empty() => {
                answer.write(&i18n::text(settings::language(app), Text::Refused));
                break Ok(());
            }
            _ => {}
        }
        if output.tool_calls.is_empty() {
            break Ok(());
        }

        for call in &output.tool_calls {
            let done = agent::run(
                app,
                agent::Call {
                    message_id: &turn.id,
                    call,
                    tainted,
                    budget: ImageBudget::API,
                    cancel: &turn.cancel,
                },
            )
            .await;
            tainted |= done.tainted;
            answer.tools.push(done.trace);
            let mut text = done.text;
            let repeat = guard.after_call(&call.name, &call.arguments.to_string(), &text);
            if repeat == Repeat::Hint {
                text.push_str(
                    "\n(The same call has now given the same result several times. Do something \
                     else, or tell the user what is in the way.)",
                );
            }
            let image = done.image.map(|image| ImageAttachment {
                mime_type: image.mime.to_owned(),
                base64_data: image.base64,
            });
            messages.push(BrainMessage::tool_result(call, text, image, done.failed));
            if repeat == Repeat::Stop {
                answer.begin_step();
                answer.write(&i18n::text(settings::language(app), Text::GoingInCircles));
                break 'turn Ok(());
            }
        }

        // Finding one's way on a screen is hard: the small model hands over to the bigger one,
        // and takes it back if that one is not available.
        if output.tool_calls.iter().any(|call| uses_screen(&call.name)) {
            effort = effort.max(Effort::Medium);
            let small = brain
                .registry
                .find(&candidate.model)
                .is_some_and(|spec| spec.role == ModelRole::Fast);
            let bigger = brain
                .registry
                .default_for(ProviderId::Gemini, ModelRole::Agent)
                .filter(|_| small && candidate.provider == ProviderId::Gemini);
            if let Some(bigger) = bigger {
                let bigger = Candidate {
                    provider: ProviderId::Gemini,
                    model: bigger.id.clone(),
                };
                // Once only: when it failed before, it stands in front of us in the line.
                if !line[..=at].contains(&bigger) {
                    tracing::info!(model = %bigger.model, "the bigger model works on the screen");
                    line.retain(|other| *other != bigger);
                    let here = line
                        .iter()
                        .position(|other| *other == candidate)
                        .unwrap_or(at);
                    line.insert(here + 1, bigger);
                    line.insert(here + 2, candidate);
                    at = here + 1;
                    continues = None;
                }
            }
        }
    };

    for (candidate, spent) in usage.into_values() {
        record_usage(&brain, &candidate, spent);
    }
    (line[at].clone(), result)
}

fn record_usage(brain: &BrainState, candidate: &Candidate, usage: TurnUsage) {
    if usage == TurnUsage::default() {
        return;
    }
    // A subscription costs nothing per request.
    let cost_usd = if candidate.provider == ProviderId::ChatGptPlan {
        0.0
    } else {
        brain
            .registry
            .find(&candidate.model)
            .or_else(|| {
                brain
                    .registry
                    .default_for(candidate.provider, ModelRole::Agent)
            })
            .map_or(0.0, |spec| {
                spec.pricing
                    .estimate_usd(usage.input_tokens, usage.output_tokens, 0, 0)
            })
    };
    let record = UsageRecord {
        timestamp_ms: AppStore::now_ms(),
        provider: candidate.provider,
        model: candidate.model.clone(),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        audio_in_tokens: 0,
        audio_out_tokens: 0,
        cost_usd,
    };
    if let Err(error) = brain.store.record_usage(&record) {
        tracing::warn!(%error, "the usage could not be saved");
    }
}

/// One model turn.
async fn stream(
    app: &AppHandle,
    candidate: &Candidate,
    mut request: BrainRequest,
    cancel: &CancellationToken,
    on_event: impl FnMut(ProviderEvent),
) -> Result<TurnOutput, ProviderError> {
    let brain = app.state::<BrainState>();
    let key = |provider| {
        brain
            .secrets
            .get_api_key(provider)
            .ok()
            .flatten()
            .ok_or_else(|| ProviderError::Auth("no key is stored".to_owned()))
    };
    match candidate.provider {
        ProviderId::Gemini => {
            let key = key(ProviderId::Gemini)?;
            brain
                .gemini
                .stream(key.expose(), &request, cancel, on_event)
                .await
        }
        ProviderId::OpenAi => {
            let key = key(ProviderId::OpenAi)?;
            brain
                .openai
                .stream(
                    key.expose(),
                    OpenAiAccess::ApiKey,
                    &request,
                    cancel,
                    on_event,
                )
                .await
        }
        ProviderId::ChatGptPlan => {
            let token = accounts::chatgpt_token(&brain).await?;
            request.model = accounts::plan_model(&brain, &token, &candidate.model).await;
            brain
                .openai
                .stream(
                    token.expose(),
                    OpenAiAccess::ChatGptPlan,
                    &request,
                    cancel,
                    on_event,
                )
                .await
        }
        ProviderId::Anthropic => {
            let key = key(ProviderId::Anthropic)?;
            brain
                .anthropic
                .stream(key.expose(), &request, cancel, on_event)
                .await
        }
        ProviderId::Antigravity | ProviderId::ClaudeCode => Err(ProviderError::Protocol(
            "this account answers through its own program".to_owned(),
        )),
    }
}

/// Asks a connected account to search the web itself.
pub async fn provider_search(
    app: &AppHandle,
    query: &str,
) -> Result<(String, Vec<Citation>), String> {
    let cancel = agent::stop_token(app);
    let mut last = "no account that can search is connected".to_owned();
    for candidate in candidates(app).into_iter().filter(|candidate| {
        !matches!(
            candidate.provider,
            ProviderId::Antigravity | ProviderId::ClaudeCode
        )
    }) {
        let request = BrainRequest {
            model: candidate.model.clone(),
            system_instruction: prompts::system(app, Style::Written),
            messages: vec![BrainMessage::user(
                format!(
                    "Search the web and answer briefly, with the facts and their date: {query}"
                ),
                Vec::new(),
            )],
            tools: Vec::new(),
            enable_search: true,
            effort: Some(Effort::Low),
            continues: None,
        };
        let mut citations = Vec::new();
        let result = stream(app, &candidate, request, &cancel, |event| {
            if let ProviderEvent::Citation(citation) = event {
                citations.push(citation);
            }
        })
        .await;
        match result {
            Ok(output) if !output.text.trim().is_empty() && !citations.is_empty() => {
                return Ok((output.text, citations));
            }
            // Without a source it is a guess, not a search result.
            Ok(_) => "the model answered without searching".clone_into(&mut last),
            Err(ProviderError::Cancelled) => return Err("stopped".to_owned()),
            Err(error) => last = error.to_string(),
        }
    }
    Err(last)
}

// ---- Commands ----

#[tauri::command]
pub async fn usage_summary(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<UsageSummary, IpcError> {
    ipc::guard(&window, Command::UsageSummary)?;
    let limit = settings::current(&app).providers.daily_spend_limit_usd;
    app.state::<BrainState>()
        .store
        .usage_summary(limit, system::utc_offset_ms())
        .map_err(|e| IpcError::internal("could not read the usage", &e))
}

#[tauri::command]
pub async fn conversation_history(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<HistoryPayload, IpcError> {
    ipc::guard(&window, Command::ConversationHistory)?;
    let brain = app.state::<BrainState>();
    let current = brain.conversation().clone();
    let recent = brain.store.list_conversations(30).unwrap_or_default();
    Ok(HistoryPayload { current, recent })
}

/// Opens an earlier conversation; it goes on from there.
#[tauri::command]
pub async fn conversation_open(
    window: WebviewWindow,
    app: AppHandle,
    id: String,
) -> Result<Conversation, IpcError> {
    ipc::guard(&window, Command::ConversationOpen)?;
    // The id becomes a file name.
    if Uuid::parse_str(&id).is_err() {
        return Err(IpcError::invalid("not a conversation id"));
    }
    let brain = app.state::<BrainState>();
    let found = brain
        .store
        .load_conversation(&id)
        .map_err(|e| IpcError::internal("could not read the conversation", &e))?
        .ok_or_else(|| IpcError::invalid("this conversation does not exist"))?;
    brain.cancel_turn();
    *brain.conversation() = found.clone();
    Ok(found)
}

#[tauri::command]
pub async fn conversation_new(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Conversation, IpcError> {
    ipc::guard(&window, Command::ConversationNew)?;
    let brain = app.state::<BrainState>();
    brain.cancel_turn();
    let fresh = brain.store.new_conversation();
    *brain.conversation() = fresh.clone();
    Ok(fresh)
}

#[tauri::command]
pub async fn conversation_stop(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::ConversationStop)?;
    app.state::<BrainState>().cancel_turn();
    Ok(())
}

#[tauri::command]
pub async fn conversation_search(
    window: WebviewWindow,
    app: AppHandle,
    query: String,
) -> Result<Vec<SearchHit>, IpcError> {
    ipc::guard(&window, Command::ConversationSearch)?;
    app.state::<BrainState>()
        .store
        .search_messages(&query, 25)
        .map_err(|e| IpcError::internal("could not search the conversations", &e))
}

#[tauri::command]
pub async fn memory_read(window: WebviewWindow, app: AppHandle) -> Result<String, IpcError> {
    ipc::guard(&window, Command::MemoryRead)?;
    app.state::<BrainState>()
        .store
        .read_memory()
        .map_err(|e| IpcError::internal("could not read the memory", &e))
}

#[tauri::command]
pub async fn memory_write(
    window: WebviewWindow,
    app: AppHandle,
    content: String,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::MemoryWrite)?;
    app.state::<BrainState>()
        .store
        .write_memory(&content)
        .map_err(|e| IpcError::internal("could not write the memory", &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models(line: &[Candidate]) -> Vec<&str> {
        line.iter().map(|c| c.model.as_str()).collect()
    }

    #[test]
    fn the_picked_model_comes_first_and_expensive_ones_never_by_themselves() {
        let registry = ModelsRegistry::embedded();
        let prefs = ProviderPrefs {
            gemini_model: "gemini-3.5-flash-lite".to_owned(),
            ..ProviderPrefs::default()
        };
        let line = line_up(
            &prefs,
            &registry,
            &[ProviderId::Gemini, ProviderId::Anthropic],
        );
        assert_eq!(line[0].model, "gemini-3.5-flash-lite");
        assert!(models(&line).contains(&"gemini-helium"));
        assert!(models(&line).contains(&"claude-sonnet-5-6"));
        assert!(!models(&line).contains(&"gemini-4-neon"));
        assert!(!models(&line).contains(&"claude-opus-5-6"));
        assert!(line.iter().all(|c| c.provider != ProviderId::OpenAi));
        let gemini_ends = line.iter().rposition(|c| c.provider == ProviderId::Gemini);
        let claude_starts = line
            .iter()
            .position(|c| c.provider == ProviderId::Anthropic);
        assert!(gemini_ends < claude_starts);

        assert!(line_up(&prefs, &registry, &[]).is_empty());
    }

    #[test]
    fn the_picked_expensive_model_is_respected() {
        let prefs = ProviderPrefs {
            active_brain: ProviderId::Anthropic,
            anthropic_model: "claude-opus-5-6".to_owned(),
            ..ProviderPrefs::default()
        };
        let line = line_up(
            &prefs,
            &ModelsRegistry::embedded(),
            &[ProviderId::Anthropic],
        );
        assert_eq!(line[0].model, "claude-opus-5-6");
    }

    #[test]
    fn history_starts_with_the_user_and_stays_small() {
        let said = |role, text: &str| ChatMessage {
            role,
            ..crate::app_tools::note(text.to_owned())
        };
        let mut messages = vec![
            said(MessageRole::Assistant, "eski"),
            said(MessageRole::User, "bir"),
            said(MessageRole::Assistant, "iki"),
        ];
        let history = recent_history(&messages);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].text, "bir");

        for _ in 0..50 {
            messages.push(said(MessageRole::User, &"ş".repeat(10_000)));
        }
        let history = recent_history(&messages);
        assert!(history.len() < 10);
        assert!(history.iter().map(|m| m.text.len()).sum::<usize>() <= HISTORY_CHARS);
    }
}
