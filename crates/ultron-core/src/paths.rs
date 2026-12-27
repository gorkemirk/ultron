//! Where Ultron keeps its files.
//!
//! Everything Ultron writes lives under one per-user directory
//! (`%LOCALAPPDATA%\Ultron` by default) so that it is easy to find, back up and delete.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::app::DATA_DIR_NAME;

/// Environment variable that relocates the whole data directory (tests, portable use).
pub const DATA_DIR_ENV: &str = "ULTRON_DATA_DIR";

/// Root of all local data.
pub fn data_dir() -> PathBuf {
    resolve_data_dir(
        std::env::var_os(DATA_DIR_ENV),
        std::env::var_os("LOCALAPPDATA"),
        std::env::temp_dir(),
    )
}

/// WebView2 user data folder. Every window shares it, so every window must also use the same
/// browser arguments (WebView2 refuses to mix them inside one folder).
pub fn webview_dir() -> PathBuf {
    data_dir().join("webview")
}

/// Log files.
pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

fn resolve_data_dir(
    explicit: Option<OsString>,
    local_app_data: Option<OsString>,
    fallback: PathBuf,
) -> PathBuf {
    if let Some(dir) = explicit.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    local_app_data
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or(fallback)
        .join(DATA_DIR_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_override_wins_and_is_used_verbatim() {
        let dir = resolve_data_dir(
            Some("D:\\portable\\ultron-data".into()),
            Some("C:\\Users\\someone\\AppData\\Local".into()),
            PathBuf::from("C:\\Temp"),
        );
        assert_eq!(dir, PathBuf::from("D:\\portable\\ultron-data"));
    }

    #[test]
    fn defaults_to_local_app_data() {
        let dir = resolve_data_dir(
            None,
            Some("C:\\Users\\someone\\AppData\\Local".into()),
            PathBuf::from("C:\\Temp"),
        );
        assert_eq!(
            dir,
            PathBuf::from("C:\\Users\\someone\\AppData\\Local").join(DATA_DIR_NAME)
        );
    }

    #[test]
    fn empty_values_count_as_missing() {
        let dir = resolve_data_dir(Some("".into()), Some("".into()), PathBuf::from("C:\\Temp"));
        assert_eq!(dir, PathBuf::from("C:\\Temp").join(DATA_DIR_NAME));
    }
}
