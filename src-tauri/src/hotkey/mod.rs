//! Global keyboard shortcuts: registration, push-to-talk vs tap-to-toggle handling, capture
//! suspension for the settings window, and status reporting.

pub mod bindings;
pub mod gesture;
pub mod vk;
mod win32;

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use ultron_core::hotkey::Chord;
use ultron_core::settings::Hotkeys;

use self::bindings::{Edge, Outcome, Refusal};
use self::gesture::{TalkCommand, TalkGesture};
use self::vk::Registration;
use self::win32::Worker;
use crate::ipc::{self, Command, IpcError};
use crate::{orb, panel, settings_window};

/// Event sent to the settings window whenever shortcut registration changes.
pub const STATUS_EVENT: &str = "hotkeys:status";

const ID_TALK: i32 = 1;
const ID_PANEL: i32 = 2;

/// Mirrors `HotkeyAction` in `src/lib/ipc/settings.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    Talk,
    Panel,
}

/// Mirrors `HotkeyStatus.problem` in `src/lib/ipc/settings.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyProblem {
    InUse,
    Failed,
}

/// Mirrors `HotkeyStatus` in `src/lib/ipc/settings.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HotkeyStatus {
    pub action: HotkeyAction,
    pub chord: String,
    pub registered: bool,
    pub problem: Option<HotkeyProblem>,
}

/// Managed state for global shortcuts.
pub struct HotkeyManager {
    worker: Option<Worker>,
    state: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    hotkeys: Hotkeys,
    capturing: bool,
    statuses: Vec<HotkeyStatus>,
    gesture: TalkGesture,
}

impl HotkeyManager {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts the hotkey thread and registers the initial shortcuts from `hotkeys`.
pub fn init(app: &AppHandle, hotkeys: &Hotkeys) {
    let handle = app.clone();
    let worker = match Worker::spawn(move |edge| on_edge(&handle, edge)) {
        Ok(worker) => Some(worker),
        Err(error) => {
            tracing::error!(%error, "global shortcuts are unavailable");
            None
        }
    };

    app.manage(HotkeyManager {
        worker,
        state: Mutex::new(Inner {
            hotkeys: hotkeys.clone(),
            capturing: false,
            statuses: default_statuses(hotkeys),
            gesture: TalkGesture::default(),
        }),
    });

    apply(app, hotkeys);
}

/// Applies `hotkeys` to Windows (unless capture mode is active, in which case they are stored
/// and will be registered as soon as capture ends).
pub fn apply(app: &AppHandle, hotkeys: &Hotkeys) {
    let Some(manager) = app.try_state::<HotkeyManager>() else {
        return;
    };
    let capturing = {
        let mut inner = manager.lock();
        inner.hotkeys = hotkeys.clone();
        inner.capturing
    };

    if capturing {
        return;
    }

    let statuses = sync_registrations(&manager, hotkeys);
    {
        manager.lock().statuses = statuses.clone();
    }
    log_statuses(&statuses);
    ipc::emit_to(app, settings_window::LABEL, STATUS_EVENT, statuses);
}

/// Suspends (`true`) or restores (`false`) global shortcuts while the settings window records a
/// new chord.
pub fn set_capturing(app: &AppHandle, capturing: bool) {
    let Some(manager) = app.try_state::<HotkeyManager>() else {
        return;
    };
    let (changed, hotkeys) = {
        let mut inner = manager.lock();
        let changed = inner.capturing != capturing;
        inner.capturing = capturing;
        (changed, inner.hotkeys.clone())
    };
    if !changed {
        return;
    }

    if capturing {
        if let Some(worker) = &manager.worker {
            worker.apply(Vec::new());
        }
        tracing::debug!("global shortcuts suspended for capture");
    } else {
        let statuses = sync_registrations(&manager, &hotkeys);
        {
            manager.lock().statuses = statuses.clone();
        }
        tracing::debug!("global shortcuts restored after capture");
        ipc::emit_to(app, settings_window::LABEL, STATUS_EVENT, statuses);
    }
}

/// The last known registration status of every shortcut action.
pub fn statuses(app: &AppHandle) -> Vec<HotkeyStatus> {
    app.try_state::<HotkeyManager>()
        .map(|manager| manager.lock().statuses.clone())
        .unwrap_or_default()
}

/// Frontend command: registration status of each shortcut. Settings window only.
#[tauri::command]
pub async fn hotkeys_status(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Vec<HotkeyStatus>, IpcError> {
    ipc::guard(&window, Command::HotkeysStatus)?;
    Ok(statuses(&app))
}

/// Frontend command: suspends or restores global shortcuts while recording one. Settings window
/// only.
#[tauri::command]
pub async fn hotkeys_capture(
    window: WebviewWindow,
    app: AppHandle,
    capturing: bool,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::HotkeysCapture)?;
    set_capturing(&app, capturing);
    Ok(())
}

fn default_statuses(hotkeys: &Hotkeys) -> Vec<HotkeyStatus> {
    vec![
        HotkeyStatus {
            action: HotkeyAction::Talk,
            chord: hotkeys.talk.clone(),
            registered: false,
            problem: None,
        },
        HotkeyStatus {
            action: HotkeyAction::Panel,
            chord: hotkeys.panel.clone(),
            registered: false,
            problem: None,
        },
    ]
}

fn sync_registrations(manager: &HotkeyManager, hotkeys: &Hotkeys) -> Vec<HotkeyStatus> {
    let entries = [
        (ID_TALK, HotkeyAction::Talk, hotkeys.talk.as_str()),
        (ID_PANEL, HotkeyAction::Panel, hotkeys.panel.as_str()),
    ];

    let mut wanted: Vec<(i32, Registration)> = Vec::new();
    let mut parsed_ok: Vec<(i32, bool)> = Vec::new();

    for (id, _, text) in entries {
        if text.trim().is_empty() {
            parsed_ok.push((id, false));
            continue;
        }
        match Chord::parse_setting(text)
            .ok()
            .flatten()
            .and_then(|chord| vk::registration(&chord))
        {
            Some(reg) => {
                wanted.push((id, reg));
                parsed_ok.push((id, true));
            }
            None => parsed_ok.push((id, false)),
        }
    }

    let outcomes: Vec<(i32, Outcome)> = match &manager.worker {
        Some(worker) => worker.apply(wanted),
        None => wanted
            .into_iter()
            .map(|(id, _)| (id, Err(Refusal::Other)))
            .collect(),
    };

    entries
        .into_iter()
        .map(|(id, action, text)| {
            if text.trim().is_empty() {
                return HotkeyStatus {
                    action,
                    chord: String::new(),
                    registered: false,
                    problem: None,
                };
            }
            let valid = parsed_ok
                .iter()
                .find(|(entry_id, _)| *entry_id == id)
                .is_some_and(|(_, ok)| *ok);
            if !valid {
                return HotkeyStatus {
                    action,
                    chord: text.to_owned(),
                    registered: false,
                    problem: Some(HotkeyProblem::Failed),
                };
            }
            match outcomes
                .iter()
                .find(|(entry_id, _)| *entry_id == id)
                .map(|(_, o)| *o)
            {
                Some(Ok(())) => HotkeyStatus {
                    action,
                    chord: text.to_owned(),
                    registered: true,
                    problem: None,
                },
                Some(Err(Refusal::InUse)) => HotkeyStatus {
                    action,
                    chord: text.to_owned(),
                    registered: false,
                    problem: Some(HotkeyProblem::InUse),
                },
                _ => HotkeyStatus {
                    action,
                    chord: text.to_owned(),
                    registered: false,
                    problem: Some(HotkeyProblem::Failed),
                },
            }
        })
        .collect()
}

fn log_statuses(statuses: &[HotkeyStatus]) {
    for status in statuses {
        if status.chord.is_empty() {
            tracing::info!(action = ?status.action, "shortcut disabled");
        } else if status.registered {
            tracing::info!(action = ?status.action, chord = %status.chord, "shortcut registered");
        } else {
            tracing::warn!(
                action = ?status.action,
                chord = %status.chord,
                problem = ?status.problem,
                "shortcut could not be registered"
            );
        }
    }
}

/// Runs on the hotkey thread whenever a registered chord goes down or up. Keep it non-blocking.
fn on_edge(app: &AppHandle, edge: Edge) {
    match edge {
        Edge::Pressed(ID_PANEL) => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || panel::toggle(&handle));
        }
        Edge::Released(ID_PANEL) => {}
        Edge::Pressed(ID_TALK) => {
            let command = {
                let Some(manager) = app.try_state::<HotkeyManager>() else {
                    return;
                };
                let open = orb::is_listening(app);
                manager.lock().gesture.press(Instant::now(), open)
            };
            if let Some(command) = command {
                handle_talk_command(app, command);
            }
        }
        Edge::Released(ID_TALK) => {
            let command = {
                let Some(manager) = app.try_state::<HotkeyManager>() else {
                    return;
                };
                manager.lock().gesture.release(Instant::now())
            };
            if let Some(command) = command {
                handle_talk_command(app, command);
            }
        }
        _ => {}
    }
}

fn handle_talk_command(app: &AppHandle, command: TalkCommand) {
    match command {
        TalkCommand::Start => {
            tracing::debug!("talk shortcut: start");
            if let Err(error) = crate::voice::start(app) {
                tracing::info!(code = ?error.code, "voice start declined: {}", error.message);
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || panel::show(&handle));
            }
        }
        TalkCommand::Stop => {
            tracing::debug!("talk shortcut: stop");
            crate::voice::stop(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_serializes_the_way_the_frontend_expects() {
        let status = HotkeyStatus {
            action: HotkeyAction::Talk,
            chord: "Ctrl+Alt+Space".to_owned(),
            registered: false,
            problem: Some(HotkeyProblem::InUse),
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::json!({
                "action": "talk",
                "chord": "Ctrl+Alt+Space",
                "registered": false,
                "problem": "in_use"
            })
        );
    }
}
