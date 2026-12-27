//! The speech worker: a process of its own that owns the microphone while no live voice session
//! does. It listens for the wake words, and for whole sentences during a local conversation.
//!
//! It is a separate process because the speech library ends the process on some errors. When
//! that happens it is started again, so that calling Ultron keeps working for days.

use std::process::Stdio;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use ultron_speech::{WorkerCommand, WorkerEvent};

use crate::ipc::{self, Command as IpcCommand, IpcError};
use crate::{agent, orb, overlay, settings, settings_window, voice};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FIRST_RESTART: Duration = Duration::from_secs(1);
const LAST_RESTART: Duration = Duration::from_secs(60);
/// A worker that ran this long was healthy: the next restart is quick again.
const HEALTHY: Duration = Duration::from_secs(120);
const PROBLEM_ON_SCREEN: Duration = Duration::from_secs(7);

pub const SPEECH_STATUS_EVENT: &str = "speech:status";

#[derive(Debug, Clone, Default, Serialize)]
pub struct SpeechWorkerStatus {
    pub enabled: bool,
    pub running: bool,
    pub listening: bool,
    pub model_found: bool,
    pub model_dir: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Default)]
struct Inner {
    /// Ends the worker when dropped.
    worker: Option<mpsc::UnboundedSender<WorkerCommand>>,
    /// Counts the workers wanted, so that the keeper of an older one stops.
    number: u64,
    paused: bool,
    dictation: bool,
    status: SpeechWorkerStatus,
}

#[derive(Default)]
pub struct SpeechSupervisor(Mutex<Inner>);

impl SpeechSupervisor {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, command: WorkerCommand) {
        if let Some(worker) = &self.lock().worker {
            let _ = worker.send(command);
        }
    }
}

fn update_status(app: &AppHandle, change: impl FnOnce(&mut SpeechWorkerStatus)) {
    let status = {
        let supervisor = app.state::<SpeechSupervisor>();
        let mut inner = supervisor.lock();
        change(&mut inner.status);
        inner.status.clone()
    };
    ipc::emit_to(app, settings_window::LABEL, SPEECH_STATUS_EVENT, status);
}

pub fn init(app: &AppHandle) {
    app.manage(SpeechSupervisor::default());
    sync_with_settings(app);
}

fn configuration(app: &AppHandle) -> WorkerCommand {
    let wake = settings::current(app).wake;
    WorkerCommand::Configure {
        // Without the wake word the worker still serves local conversations.
        phrases: if wake.enabled {
            wake.phrases
        } else {
            Vec::new()
        },
        mic_device: wake.mic_device,
        muted: orb::muted(app),
    }
}

/// Gives the microphone away or takes it back.
pub fn set_paused(app: &AppHandle, paused: bool) {
    if let Some(supervisor) = app.try_state::<SpeechSupervisor>() {
        supervisor.lock().paused = paused;
        supervisor.send(WorkerCommand::SetPaused { paused });
    }
}

/// Switches between waiting for a wake word and writing down whole sentences.
pub fn set_dictation(app: &AppHandle, active: bool) {
    let Some(supervisor) = app.try_state::<SpeechSupervisor>() else {
        return;
    };
    supervisor.lock().dictation = active;
    if active {
        ensure_worker(app);
    }
    supervisor.send(WorkerCommand::SetDictation { active });
    if !active {
        // It may have been started for this conversation only.
        sync_with_settings(app);
    }
}

/// Starts, reconfigures or ends the worker as the settings and the microphone switch say.
pub fn sync_with_settings(app: &AppHandle) {
    let Some(supervisor) = app.try_state::<SpeechSupervisor>() else {
        return;
    };
    let enabled = settings::current(app).wake.enabled;
    if enabled || supervisor.lock().dictation {
        ensure_worker(app);
        supervisor.send(configuration(app));
        update_status(app, |s| s.enabled = enabled);
        return;
    }
    let ended = {
        let mut inner = supervisor.lock();
        inner.number += 1;
        inner.worker.take()
    };
    if let Some(worker) = ended {
        let _ = worker.send(WorkerCommand::Shutdown);
    }
    update_status(app, |s| {
        s.enabled = false;
        s.running = false;
        s.listening = false;
    });
}

fn ensure_worker(app: &AppHandle) {
    let supervisor = app.state::<SpeechSupervisor>();
    let mut inner = supervisor.lock();
    if inner.worker.is_some() {
        return;
    }
    inner.number += 1;
    let number = inner.number;
    let (sender, commands) = mpsc::unbounded_channel();
    inner.worker = Some(sender);
    drop(inner);
    tauri::async_runtime::spawn(keep_running(app.clone(), number, commands));
}

/// Runs the worker and starts it again until it is no longer wanted.
async fn keep_running(
    app: AppHandle,
    number: u64,
    mut commands: mpsc::UnboundedReceiver<WorkerCommand>,
) {
    let mut wait = FIRST_RESTART;
    loop {
        let started = Instant::now();
        let error = match start_process() {
            Ok(process) => {
                // Commands from before are part of what it is told now.
                while commands.try_recv().is_ok() {}
                run_process(&app, process, &mut commands).await
            }
            Err(error) => Some(error),
        };
        let wanted = app.state::<SpeechSupervisor>().lock().number == number;
        if !wanted {
            tracing::info!("the speech worker ended");
            return;
        }
        if started.elapsed() >= HEALTHY {
            wait = FIRST_RESTART;
        }
        tracing::warn!(?error, restart_in = ?wait, "the speech worker ended by itself");
        update_status(&app, |s| {
            s.running = false;
            s.listening = false;
            if error.is_some() {
                s.last_error = error;
            }
        });
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LAST_RESTART);
        if app.state::<SpeechSupervisor>().lock().number != number {
            return;
        }
    }
}

fn start_process() -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .arg("--speech-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())
}

async fn run_process(
    app: &AppHandle,
    mut process: Child,
    commands: &mut mpsc::UnboundedReceiver<WorkerCommand>,
) -> Option<String> {
    let (Some(mut input), Some(output)) = (process.stdin.take(), process.stdout.take()) else {
        return Some("the speech worker has no input or output".to_owned());
    };
    update_status(app, |s| s.running = true);

    let (paused, dictation) = {
        let supervisor = app.state::<SpeechSupervisor>();
        let inner = supervisor.lock();
        (inner.paused, inner.dictation)
    };
    let first = [
        configuration(app),
        WorkerCommand::SetDictation { active: dictation },
        WorkerCommand::SetPaused { paused },
    ];
    let write = async {
        for command in first {
            if !send(&mut input, &command).await {
                return;
            }
        }
        while let Some(command) = commands.recv().await {
            let last = matches!(command, WorkerCommand::Shutdown);
            if !send(&mut input, &command).await || last {
                return;
            }
        }
    };
    let read = async {
        let mut lines = BufReader::new(output).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            match serde_json::from_str(&line) {
                Ok(event) => on_event(app, event),
                Err(error) => tracing::debug!(%error, "the speech worker said something else"),
            }
        }
    };
    tokio::select! {
        () = write => {}
        () = read => {}
    }
    // Asked to end, it does so at once. A stuck one is killed when `process` is dropped.
    drop(input);
    let _ = tokio::time::timeout(Duration::from_secs(2), process.wait()).await;
    None
}

async fn send(input: &mut tokio::process::ChildStdin, command: &WorkerCommand) -> bool {
    let Ok(line) = serde_json::to_string(command) else {
        return true;
    };
    input
        .write_all(format!("{line}\n").as_bytes())
        .await
        .is_ok()
        && input.flush().await.is_ok()
}

fn on_event(app: &AppHandle, event: WorkerEvent) {
    match event {
        WorkerEvent::Ready { version } => tracing::info!(%version, "the speech worker is ready"),
        WorkerEvent::Configured {
            phrase_count,
            muted,
        } => tracing::debug!(phrase_count, muted, "the speech worker is configured"),
        WorkerEvent::Status {
            listening,
            model_found,
            model_dir,
            last_error,
        } => {
            tracing::info!(listening, model_found, ?last_error, "speech worker status");
            if let Some(error) = &last_error {
                voice::on_worker_problem(app, error);
            }
            update_status(app, |s| {
                s.listening = listening;
                s.model_found = model_found;
                s.model_dir = model_dir;
                s.last_error = last_error;
            });
        }
        WorkerEvent::WakeDetected { phrase, score, .. } => wake(app, &phrase, score),
        WorkerEvent::DictationPartial { text } => voice::on_partial(app, text),
        WorkerEvent::DictationFinal { text } => voice::on_final(app, text),
        WorkerEvent::MicLevel { rms } => voice::on_level(app, rms),
        WorkerEvent::Error { message } => {
            tracing::warn!(%message, "the speech worker reported an error");
            update_status(app, |s| s.last_error = Some(message));
        }
        WorkerEvent::NormalizedTts { .. } | WorkerEvent::Transcript { .. } => {}
    }
}

fn wake(app: &AppHandle, phrase: &str, score: f32) {
    if voice::is_active(app) || orb::muted(app) {
        return;
    }
    tracing::info!(phrase, score, "called by its name");
    if let Err(error) = voice::start(app) {
        tracing::warn!(?error, "a conversation could not be started");
        // Being called must never lead to nothing.
        orb::flash_error(app);
        overlay::show_for(app, PROBLEM_ON_SCREEN);
        voice::caption(app, error.message);
        agent::show_panel(app);
    }
}

#[tauri::command]
pub async fn speech_status(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<SpeechWorkerStatus, IpcError> {
    ipc::guard(&window, IpcCommand::SpeechStatus)?;
    Ok(app.state::<SpeechSupervisor>().lock().status.clone())
}
