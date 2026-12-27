//! The Rust side of the contract in `src/lib/ipc/`: the error every command rejects with, the
//! rule for which window may call which command, and the two ways an event leaves the main
//! process.
//!
//! The windows are not equally trusted. The stage only draws; the panel talks to the assistant;
//! the settings window changes how the app behaves. Tauri would let any of them call any app
//! command (app commands carry no ACL unless the build script declares one), so every command
//! takes the calling window and asks [`guard`] first. The rule itself is [`allowed`]: one pure
//! function, tested against the whole table.
//!
//! The capability files under `capabilities/` cover the other half: which of Tauri's own
//! commands a window may use (only listening to events).

use serde::Serialize;
use tauri::{AppHandle, Emitter, WebviewWindow};

use crate::overlay::stage;
use crate::{panel, settings_window};

/// Mirrors `IPC_ERROR_CODES` in `src/lib/ipc/core.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    /// The arguments make no sense.
    Invalid,
    /// This window is not allowed to use this command.
    Forbidden,
    /// No AI account is connected yet.
    NotConnected,
    /// The feature exists but cannot work right now (no microphone, offline, ...).
    Unavailable,
    /// A bug or an unexpected system error; details are in the log file.
    Internal,
}

/// What every command rejects with. `message` is English and meant for the log, not the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IpcError {
    pub code: IpcErrorCode,
    pub message: String,
}

impl IpcError {
    pub fn new(code: IpcErrorCode, message: impl Into<String>) -> Self {
        IpcError {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Invalid, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Forbidden, message)
    }

    pub fn not_connected(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::NotConnected, message)
    }

    /// Writes the real error to the log and returns the `internal` error the window gets.
    /// `what` says what was being attempted, for example "could not save the settings".
    pub fn internal(what: &str, error: &dyn std::fmt::Display) -> Self {
        tracing::error!(%error, "{what}");
        Self::new(
            IpcErrorCode::Internal,
            format!("{what}; details are in the log file"),
        )
    }
}

impl From<anyhow::Error> for IpcError {
    fn from(error: anyhow::Error) -> Self {
        // `{:#}` keeps the whole chain of causes on one line.
        IpcError::internal("a command failed", &format_args!("{error:#}"))
    }
}

impl From<tauri::Error> for IpcError {
    fn from(error: tauri::Error) -> Self {
        IpcError::internal("a command failed inside Tauri", &error)
    }
}

/// Every command of the contract, including the ones whose implementation arrives later, so
/// that the access rule is complete and tested from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    FrontendLog,
    OrbState,
    OrbPreview,
    AppInfo,
    AppQuit,
    MuteGet,
    MuteSet,
    SettingsGet,
    SettingsSet,
    SettingsOpen,
    SettingsInitialSection,
    MonitorsList,
    HotkeysStatus,
    HotkeysCapture,
    PanelHide,
    PanelVisible,
    OverlayVisible,
    ConversationSend,
    ConversationHistory,
    ConversationNew,
    ConversationOpen,
    ConversationStop,
    ConversationSearch,
    AccountsList,
    AccountSetApiKey,
    AccountRemove,
    UsageSummary,
    VoiceStart,
    VoiceStop,
    VoiceFallbackBidi,
    VoiceNegotiateWebRtc,
    VoicePushPcm,
    VoiceReportLevels,
    VoiceRelayEvent,
    ConfirmationRespond,
    AgentEmergencyStop,
    MemoryRead,
    MemoryWrite,
    SpeechStatus,
    AccountLoginChatGpt,
    AccountLoginAntigravity,
}

/// Which windows may call a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Each of the app's own windows.
    Any,
    Panel,
    Settings,
    PanelAndSettings,
}

impl Access {
    fn admits(self, window: &str) -> bool {
        let stage = window == stage::LABEL;
        let panel = window == panel::LABEL;
        let settings = window == settings_window::LABEL;
        match self {
            Access::Any => stage || panel || settings,
            Access::Panel => panel,
            Access::Settings => settings,
            Access::PanelAndSettings => panel || settings,
        }
    }
}

impl Command {
    pub const ALL: [Command; 41] = [
        Command::FrontendLog,
        Command::OrbState,
        Command::OrbPreview,
        Command::AppInfo,
        Command::AppQuit,
        Command::MuteGet,
        Command::MuteSet,
        Command::SettingsGet,
        Command::SettingsSet,
        Command::SettingsOpen,
        Command::SettingsInitialSection,
        Command::MonitorsList,
        Command::HotkeysStatus,
        Command::HotkeysCapture,
        Command::PanelHide,
        Command::PanelVisible,
        Command::OverlayVisible,
        Command::ConversationSend,
        Command::ConversationHistory,
        Command::ConversationNew,
        Command::ConversationOpen,
        Command::ConversationStop,
        Command::ConversationSearch,
        Command::AccountsList,
        Command::AccountSetApiKey,
        Command::AccountRemove,
        Command::UsageSummary,
        Command::VoiceStart,
        Command::VoiceStop,
        Command::VoiceFallbackBidi,
        Command::VoiceNegotiateWebRtc,
        Command::VoicePushPcm,
        Command::VoiceReportLevels,
        Command::VoiceRelayEvent,
        Command::ConfirmationRespond,
        Command::AgentEmergencyStop,
        Command::MemoryRead,
        Command::MemoryWrite,
        Command::SpeechStatus,
        Command::AccountLoginChatGpt,
        Command::AccountLoginAntigravity,
    ];

    /// The name the frontend invokes, which is also the name of the Rust function.
    pub const fn name(self) -> &'static str {
        match self {
            Command::FrontendLog => "frontend_log",
            Command::OrbState => "orb_state",
            Command::OrbPreview => "orb_preview",
            Command::AppInfo => "app_info",
            Command::AppQuit => "app_quit",
            Command::MuteGet => "mute_get",
            Command::MuteSet => "mute_set",
            Command::SettingsGet => "settings_get",
            Command::SettingsSet => "settings_set",
            Command::SettingsOpen => "settings_open",
            Command::SettingsInitialSection => "settings_initial_section",
            Command::MonitorsList => "monitors_list",
            Command::HotkeysStatus => "hotkeys_status",
            Command::HotkeysCapture => "hotkeys_capture",
            Command::PanelHide => "panel_hide",
            Command::PanelVisible => "panel_visible",
            Command::OverlayVisible => "overlay_visible",
            Command::ConversationSend => "conversation_send",
            Command::ConversationHistory => "conversation_history",
            Command::ConversationNew => "conversation_new",
            Command::ConversationOpen => "conversation_open",
            Command::ConversationStop => "conversation_stop",
            Command::ConversationSearch => "conversation_search",
            Command::AccountsList => "accounts_list",
            Command::AccountSetApiKey => "account_set_api_key",
            Command::AccountRemove => "account_remove",
            Command::UsageSummary => "usage_summary",
            Command::VoiceStart => "voice_start",
            Command::VoiceStop => "voice_stop",
            Command::VoiceFallbackBidi => "voice_fallback_bidi",
            Command::VoiceNegotiateWebRtc => "voice_negotiate_webrtc",
            Command::VoicePushPcm => "voice_push_pcm",
            Command::VoiceReportLevels => "voice_report_levels",
            Command::VoiceRelayEvent => "voice_relay_event",
            Command::ConfirmationRespond => "confirmation_respond",
            Command::AgentEmergencyStop => "agent_emergency_stop",
            Command::MemoryRead => "memory_read",
            Command::MemoryWrite => "memory_write",
            Command::SpeechStatus => "speech_status",
            Command::AccountLoginChatGpt => "account_login_chatgpt",
            Command::AccountLoginAntigravity => "account_login_antigravity",
        }
    }

    pub fn from_name(name: &str) -> Option<Command> {
        Command::ALL
            .into_iter()
            .find(|command| command.name() == name)
    }

    /// Who may call it, as written next to each wrapper in `src/lib/ipc/`.
    const fn access(self) -> Access {
        match self {
            Command::FrontendLog
            | Command::OrbState
            | Command::AppInfo
            | Command::MuteGet
            | Command::SettingsGet
            | Command::PanelVisible
            | Command::OverlayVisible
            | Command::VoiceStart
            | Command::VoiceStop
            | Command::VoiceFallbackBidi
            | Command::VoiceNegotiateWebRtc
            | Command::VoicePushPcm
            | Command::VoiceReportLevels
            | Command::VoiceRelayEvent
            | Command::AgentEmergencyStop => Access::Any,
            Command::PanelHide
            | Command::SettingsOpen
            | Command::ConversationSend
            | Command::ConversationHistory
            | Command::ConversationNew
            | Command::ConversationOpen
            | Command::ConversationStop
            | Command::ConversationSearch
            | Command::ConfirmationRespond => Access::Panel,
            Command::OrbPreview
            | Command::SettingsSet
            | Command::SettingsInitialSection
            | Command::MonitorsList
            | Command::HotkeysStatus
            | Command::HotkeysCapture
            | Command::AccountSetApiKey
            | Command::AccountRemove
            | Command::MemoryRead
            | Command::MemoryWrite
            | Command::AccountLoginChatGpt
            | Command::AccountLoginAntigravity => Access::Settings,
            Command::AppQuit
            | Command::MuteSet
            | Command::AccountsList
            | Command::UsageSummary
            | Command::SpeechStatus => Access::PanelAndSettings,
        }
    }
}

/// The access rule: may the window with this label call the command with this name?
/// Anything unknown, command or window, is refused.
pub fn allowed(command: &str, window: &str) -> bool {
    Command::from_name(command).is_some_and(|command| command.access().admits(window))
}

/// The first line of every command: refuses a window that may not call it.
pub fn guard(window: &WebviewWindow, command: Command) -> Result<(), IpcError> {
    let label = window.label();
    let name = command.name();
    if allowed(name, label) {
        return Ok(());
    }
    tracing::warn!(
        window = label,
        command = name,
        "a window called a command it may not use"
    );
    Err(IpcError::forbidden(format!(
        "the `{label}` window may not call `{name}`"
    )))
}

/// Sends an event to one window. A window that does not exist (not created yet, or closed)
/// simply does not hear it; that is not an error.
pub fn emit_to<S: Serialize + Clone>(app: &AppHandle, window: &str, event: &str, payload: S) {
    if let Err(error) = app.emit_to(window, event, payload) {
        tracing::warn!(%error, window, event, "could not send an event to a window");
    }
}

/// Sends an event to every window.
pub fn emit_all<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Err(error) = app.emit(event, payload) {
        tracing::warn!(%error, event, "could not send an event to the windows");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: &str = "stage";
    const PANEL: &str = "panel";
    const SETTINGS: &str = "settings";

    /// The table as `src/lib/ipc/*.ts` states it: command, then whether the stage, the panel
    /// and the settings window may call it.
    const TABLE: [(&str, bool, bool, bool); 41] = [
        ("frontend_log", true, true, true),
        ("orb_state", true, true, true),
        ("orb_preview", false, false, true),
        ("app_info", true, true, true),
        ("app_quit", false, true, true),
        ("mute_get", true, true, true),
        ("mute_set", false, true, true),
        ("settings_get", true, true, true),
        ("settings_set", false, false, true),
        ("settings_open", false, true, false),
        ("settings_initial_section", false, false, true),
        ("monitors_list", false, false, true),
        ("hotkeys_status", false, false, true),
        ("hotkeys_capture", false, false, true),
        ("panel_hide", false, true, false),
        ("panel_visible", true, true, true),
        ("overlay_visible", true, true, true),
        ("conversation_send", false, true, false),
        ("conversation_history", false, true, false),
        ("conversation_new", false, true, false),
        ("conversation_open", false, true, false),
        ("conversation_stop", false, true, false),
        ("conversation_search", false, true, false),
        ("accounts_list", false, true, true),
        ("account_set_api_key", false, false, true),
        ("account_remove", false, false, true),
        ("usage_summary", false, true, true),
        ("voice_start", true, true, true),
        ("voice_stop", true, true, true),
        ("voice_fallback_bidi", true, true, true),
        ("voice_negotiate_webrtc", true, true, true),
        ("voice_push_pcm", true, true, true),
        ("voice_report_levels", true, true, true),
        ("voice_relay_event", true, true, true),
        ("confirmation_respond", false, true, false),
        ("agent_emergency_stop", true, true, true),
        ("memory_read", false, false, true),
        ("memory_write", false, false, true),
        ("speech_status", false, true, true),
        ("account_login_chatgpt", false, false, true),
        ("account_login_antigravity", false, false, true),
    ];

    #[test]
    fn the_window_labels_are_the_ones_the_table_uses() {
        assert_eq!(stage::LABEL, STAGE);
        assert_eq!(panel::LABEL, PANEL);
        assert_eq!(settings_window::LABEL, SETTINGS);
    }

    #[test]
    fn every_command_is_allowed_exactly_where_the_contract_says() {
        for (command, stage, panel, settings) in TABLE {
            assert_eq!(allowed(command, STAGE), stage, "{command} from the stage");
            assert_eq!(allowed(command, PANEL), panel, "{command} from the panel");
            assert_eq!(
                allowed(command, SETTINGS),
                settings,
                "{command} from the settings window"
            );
        }
    }

    #[test]
    fn the_table_covers_every_command_once() {
        let mut names: Vec<&str> = Command::ALL.iter().map(|command| command.name()).collect();
        let mut table: Vec<&str> = TABLE.iter().map(|row| row.0).collect();
        names.sort_unstable();
        table.sort_unstable();
        assert_eq!(names, table);
        names.dedup();
        assert_eq!(names.len(), Command::ALL.len(), "two commands share a name");
    }

    #[test]
    fn names_round_trip() {
        for command in Command::ALL {
            assert_eq!(Command::from_name(command.name()), Some(command));
        }
    }

    #[test]
    fn unknown_commands_and_windows_are_refused() {
        for window in [STAGE, PANEL, SETTINGS] {
            assert!(!allowed("format_disk", window));
            assert!(!allowed("", window));
            // Names are exact: no prefixes, no other letter case.
            assert!(!allowed("frontend_log ", window));
            assert!(!allowed("Frontend_Log", window));
        }
        for command in Command::ALL {
            for window in ["", "main", "Stage", "panel2", "settings "] {
                assert!(
                    !allowed(command.name(), window),
                    "{command:?} from `{window}`"
                );
            }
        }
    }

    #[test]
    fn the_stage_can_only_read() {
        let stage_commands: Vec<&str> = Command::ALL
            .iter()
            .map(|command| command.name())
            .filter(|name| allowed(name, STAGE))
            .collect();
        assert_eq!(
            stage_commands,
            [
                "frontend_log",
                "orb_state",
                "app_info",
                "mute_get",
                "settings_get",
                "panel_visible",
                "overlay_visible",
                "voice_start",
                "voice_stop",
                "voice_fallback_bidi",
                "voice_negotiate_webrtc",
                "voice_push_pcm",
                "voice_report_levels",
                "voice_relay_event",
                "agent_emergency_stop",
            ]
        );
    }

    #[test]
    fn errors_serialize_the_way_the_frontend_expects() {
        let error = IpcError::not_connected("no AI account is connected yet");
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({
                "code": "not_connected",
                "message": "no AI account is connected yet"
            })
        );
    }

    #[test]
    fn error_codes_match_the_frontend_list() {
        let codes = [
            IpcErrorCode::Invalid,
            IpcErrorCode::Forbidden,
            IpcErrorCode::NotConnected,
            IpcErrorCode::Unavailable,
            IpcErrorCode::Internal,
        ]
        .map(|code| serde_json::to_value(code).unwrap());
        assert_eq!(
            codes.to_vec(),
            [
                "invalid",
                "forbidden",
                "not_connected",
                "unavailable",
                "internal"
            ]
        );
    }

    #[test]
    fn an_internal_error_does_not_carry_the_details_to_the_window() {
        let error = IpcError::internal("could not save the settings", &"disk is full: C:\\x");
        assert_eq!(error.code, IpcErrorCode::Internal);
        assert!(error.message.starts_with("could not save the settings"));
        assert!(!error.message.contains("disk is full"));
        let error: IpcError = anyhow::anyhow!("secret detail").into();
        assert_eq!(error.code, IpcErrorCode::Internal);
        assert!(!error.message.contains("secret detail"));
    }
}
