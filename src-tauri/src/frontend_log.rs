//! Lets the windows write to the app's log. Overlay windows cannot take focus, so their
//! developer tools are out of reach; without this their errors would vanish.

use serde::Deserialize;
use tauri::WebviewWindow;

use crate::ipc::{self, Command, IpcError};

/// Longest message kept from one call, in characters.
const MAX_MESSAGE_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
    Info,
}

/// Frontend command: write one line to the log, tagged with the window it came from.
#[tauri::command]
pub fn frontend_log(window: WebviewWindow, level: Level, message: String) -> Result<(), IpcError> {
    ipc::guard(&window, Command::FrontendLog)?;
    let message = clip(&message);
    let window = window.label();
    match level {
        Level::Error => tracing::error!(window, "{message}"),
        Level::Warn => tracing::warn!(window, "{message}"),
        Level::Info => tracing::info!(window, "{message}"),
    }
    Ok(())
}

/// Cuts a message down to `MAX_MESSAGE_CHARS` and keeps it on one line, so one call is always
/// one log record of bounded size.
fn clip(message: &str) -> String {
    let mut clipped: String = message
        .chars()
        .take(MAX_MESSAGE_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if message.chars().nth(MAX_MESSAGE_CHARS).is_some() {
        clipped.push('…');
    }
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_messages_pass_through() {
        assert_eq!(clip("orb renderer: ok"), "orb renderer: ok");
    }

    #[test]
    fn long_messages_are_cut_at_a_character_boundary() {
        let long = "ğ".repeat(MAX_MESSAGE_CHARS + 10);
        let clipped = clip(&long);
        assert_eq!(clipped.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn line_breaks_cannot_forge_extra_log_records() {
        assert_eq!(clip("a\nERROR fake\r\tb"), "a ERROR fake  b");
    }
}
