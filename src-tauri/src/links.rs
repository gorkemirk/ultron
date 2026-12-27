//! Links in our windows open in the user's own browser, and our windows never leave the app.

use tauri::Url;
use tauri::webview::NewWindowResponse;

/// For `on_new_window`: a link that wants a window of its own.
pub fn open_outside(url: &Url) -> NewWindowResponse<tauri::Wry> {
    if matches!(url.scheme(), "http" | "https") {
        let address = url.to_string();
        // Starting a browser can take a moment; this is called on the main thread.
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = ultron_tools::apps::open_url(&address, false) {
                tracing::warn!(%error, "a link could not be opened");
            }
        });
    }
    NewWindowResponse::Deny
}

/// For `on_navigation`: only the pages built into the app.
pub fn is_ours(url: &Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions) && url.host_str() == Some("localhost"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_apps_own_pages_load_inside() {
        let ours = |text: &str| is_ours(&Url::parse(text).unwrap());
        assert!(ours("http://tauri.localhost/panel.html"));
        assert!(!ours("https://example.com/tauri.localhost"));
        assert!(!ours("file:///C:/x.html"));
    }
}
