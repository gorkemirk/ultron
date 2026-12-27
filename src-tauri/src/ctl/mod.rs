//! `ultron ctl ...`: a local control channel for automation, tests and debugging.
//!
//! The running app listens on a named pipe; `ultron ctl <command>` connects, sends one JSON
//! line and prints the one-line JSON reply (`{"ok":true,"result":...}` or
//! `{"ok":false,"error":"..."}`).
//!
//! The channel exists in debug builds and, in release builds, only when the app was started
//! with `--dev-ctl`. Anything it will ever be able to trigger must go through the same safety
//! gate as the agent's own tool calls.

pub mod client;
pub mod server;

use serde::{Deserialize, Serialize};
use ultron_core::OrbState;

/// Longest request line the server accepts, in bytes.
pub const MAX_LINE: usize = 64 * 1024;

pub const USAGE: &str = "commands: ping | state [auto|idle|muted|listening|thinking|speaking|acting|confirm|error] | panel show|hide|toggle | settings [section] | diag overlay | capture-exclusion on|off | monitor <index> | raise | quit";

/// Name of the pipe. One per Windows user, so two users on one PC do not collide.
pub fn pipe_name() -> String {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    format!(r"\\.\pipe\ultron-ctl-{user}")
}

/// What travels from the client to the server.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateArg {
    /// Read current state without changing it.
    Query,
    /// Release any pinned ctl override so the orb follows real activity again.
    Auto,
    /// Pin the orb to a specific state.
    Pin(OrbState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelAction {
    Show,
    Hide,
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Ping,
    State(StateArg),
    Panel(PanelAction),
    Settings(Option<String>),
    VoiceInject(String),
    DiagOverlay,
    /// Turns screenshot exclusion of the stage on or off.
    CaptureExclusion(bool),
    /// Moves the overlay to the monitor with this index.
    Monitor(usize),
    /// Puts the overlay back above other always-on-top windows.
    Raise,
    Quit,
}

impl Command {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["ping"] => Ok(Command::Ping),
            ["state"] => Ok(Command::State(StateArg::Query)),
            ["state", "auto"] => Ok(Command::State(StateArg::Auto)),
            ["state", name] => name
                .parse()
                .map(|state| Command::State(StateArg::Pin(state)))
                .map_err(|error: ultron_core::orb::UnknownOrbState| error.to_string()),
            ["panel", "show"] => Ok(Command::Panel(PanelAction::Show)),
            ["panel", "hide"] => Ok(Command::Panel(PanelAction::Hide)),
            ["panel", "toggle"] => Ok(Command::Panel(PanelAction::Toggle)),
            ["settings"] => Ok(Command::Settings(None)),
            ["settings", section] => Ok(Command::Settings(Some((*section).to_owned()))),
            ["voice", "inject", path] => Ok(Command::VoiceInject((*path).to_owned())),
            ["diag", "overlay"] => Ok(Command::DiagOverlay),
            ["capture-exclusion", "on"] => Ok(Command::CaptureExclusion(true)),
            ["capture-exclusion", "off"] => Ok(Command::CaptureExclusion(false)),
            ["monitor", index] => index
                .parse()
                .map(Command::Monitor)
                .map_err(|_| format!("`{index}` is not a monitor index")),
            ["raise"] => Ok(Command::Raise),
            ["quit"] => Ok(Command::Quit),
            [] => Err(format!("no command given; {USAGE}")),
            _ => Err(format!("unknown command `{}`; {USAGE}", words.join(" "))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str]) -> Result<Command, String> {
        let args: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        Command::parse(&args)
    }

    #[test]
    fn parses_every_command() {
        assert_eq!(parse(&["ping"]), Ok(Command::Ping));
        assert_eq!(parse(&["state"]), Ok(Command::State(StateArg::Query)));
        assert_eq!(
            parse(&["state", "auto"]),
            Ok(Command::State(StateArg::Auto))
        );
        assert_eq!(
            parse(&["state", "listening"]),
            Ok(Command::State(StateArg::Pin(OrbState::Listening)))
        );
        assert_eq!(
            parse(&["panel", "toggle"]),
            Ok(Command::Panel(PanelAction::Toggle))
        );
        assert_eq!(
            parse(&["settings", "shortcuts"]),
            Ok(Command::Settings(Some("shortcuts".to_owned())))
        );
        assert_eq!(parse(&["diag", "overlay"]), Ok(Command::DiagOverlay));
        assert_eq!(
            parse(&["capture-exclusion", "off"]),
            Ok(Command::CaptureExclusion(false))
        );
        assert_eq!(
            parse(&["capture-exclusion", "on"]),
            Ok(Command::CaptureExclusion(true))
        );
        assert_eq!(parse(&["monitor", "1"]), Ok(Command::Monitor(1)));
        assert_eq!(parse(&["raise"]), Ok(Command::Raise));
        assert_eq!(parse(&["quit"]), Ok(Command::Quit));
    }

    #[test]
    fn rejects_what_it_does_not_know() {
        assert!(parse(&[]).unwrap_err().contains("no command"));
        assert!(
            parse(&["state", "sleeping"])
                .unwrap_err()
                .contains("sleeping")
        );
        assert!(parse(&["monitor", "-1"]).is_err());
        assert!(parse(&["monitor", "left"]).is_err());
        assert!(parse(&["ping", "extra"]).is_err());
        assert!(parse(&["capture-exclusion"]).is_err());
        assert!(
            parse(&["shutdown"])
                .unwrap_err()
                .contains("unknown command")
        );
    }

    #[test]
    fn pipe_name_is_a_local_pipe_path() {
        let name = pipe_name();
        assert!(name.starts_with(r"\\.\pipe\ultron-ctl-"));
        assert!(!name[r"\\.\pipe\".len()..].contains(['\\', '/', ' ']));
    }
}
