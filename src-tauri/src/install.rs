//! Starting with Windows: a value under the user's `Run` key. No administrator rights, visible
//! and switchable in the Task Manager, whose own switch Windows keeps elsewhere and we leave
//! alone.

use crate::win32;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "Ultron";

/// Writes or removes the entry. It always names the exe that runs now, so moving the file is
/// repaired by starting it once.
pub fn sync_autostart(enabled: bool) {
    if cfg!(debug_assertions) {
        // A development build must not take the place of the installed one.
        return;
    }
    let result = if enabled {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                tracing::warn!(%error, "autostart: where is this program?");
                return;
            }
        };
        let command = format!("\"{}\" --autostart", exe.display());
        win32::set_user_value(RUN_KEY, VALUE_NAME, &command)
    } else {
        win32::delete_user_value(RUN_KEY, VALUE_NAME)
    };
    match result {
        Ok(()) => tracing::info!(enabled, "autostart is set"),
        Err(error) => tracing::warn!(%error, enabled, "autostart could not be changed"),
    }
}
