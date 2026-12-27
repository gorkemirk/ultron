//! The main role: the assistant itself.

use std::fs::{self, File, OpenOptions};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, RunEvent, WebviewWindow};
use tracing_subscriber::prelude::*;
use tracing_subscriber::{EnvFilter, fmt};
use ultron_core::app::APP_NAME;
use ultron_core::paths;

use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError};
use crate::orb::Orb;
use crate::roles::AppOptions;
use crate::{
    accounts, agent, app_tools, brain, ctl, frontend_log, hotkey, monitors, orb, overlay, panel,
    reminders, settings, settings_window, speech, tray, voice, win32,
};

/// Log files larger than this are set aside at the next start.
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const GREETING_TIME: Duration = Duration::from_secs(8);
const STAGE_LOADS: Duration = Duration::from_millis(2500);

pub fn run(options: AppOptions) -> ExitCode {
    init_logging();

    let loaded_settings = settings::load();
    let language = loaded_settings.language();

    if let Err(error) = tauri::webview_version() {
        tracing::error!(%error, "WebView2 runtime not found");
        win32::error_box(APP_NAME, &i18n::text(language, Text::WebviewMissing));
        return ExitCode::from(3);
    }

    let app = tauri::Builder::default()
        // Must be the first plugin: a second launch has to hand over and exit before anything
        // else initialises.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            tracing::info!(
                ?argv,
                "a second instance was started; it handed over to this one"
            );
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || panel::show(&handle));
        }))
        .manage(loaded_settings)
        .manage(Orb::default())
        .invoke_handler(tauri::generate_handler![
            frontend_log::frontend_log,
            orb::orb_state,
            orb::preview::orb_preview,
            orb::mute_get,
            orb::mute_set,
            settings::app_info,
            app_quit,
            settings::settings_get,
            settings::settings_set,
            settings_window::settings_open,
            settings_window::settings_initial_section,
            monitors::monitors_list,
            hotkey::hotkeys_status,
            hotkey::hotkeys_capture,
            panel::panel_hide,
            panel::panel_visible,
            overlay::overlay_visible,
            panel::conversation_send,
            brain::conversation_history,
            brain::conversation_new,
            brain::conversation_open,
            brain::conversation_stop,
            brain::conversation_search,
            accounts::accounts_list,
            accounts::account_set_api_key,
            accounts::account_remove,
            brain::usage_summary,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_fallback_bidi,
            voice::voice_negotiate_webrtc,
            voice::voice_push_pcm,
            voice::voice_report_levels,
            voice::voice_relay_event,
            agent::confirmation_respond,
            agent::agent_emergency_stop,
            brain::memory_read,
            brain::memory_write,
            accounts::account_login_chatgpt,
            accounts::account_login_antigravity,
            speech::speech_status,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            brain::init(&handle);
            agent::init(&handle);
            voice::init(&handle);
            speech::init(&handle);
            overlay::create(&handle, options.autostart)?;
            panel::create(&handle)?;
            settings_window::init(&handle)?;
            tray::create(&handle)?;
            let current_settings = settings::current(&handle);
            hotkey::init(&handle, &current_settings.hotkeys);
            if cfg!(debug_assertions) || options.dev_ctl {
                ctl::server::spawn(handle.clone());
            }
            crate::install::sync_autostart(settings::current(&handle).safety.autostart);
            reminders::watch(handle.clone());
            if !options.autostart {
                greet(handle.clone());
            }
            startup_self_check(&handle);
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                autostart = options.autostart,
                "Ultron is running"
            );
            Ok(())
        })
        .build(tauri::generate_context!());

    let app = match app {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "startup failed");
            let message = format!("{}\n\n{error}", i18n::text(language, Text::StartupFailed));
            win32::error_box(APP_NAME, &message);
            return ExitCode::FAILURE;
        }
    };

    let code = app.run_return(|_app, event| {
        // Ultron lives in the tray and the overlay: closing the last normal window (settings,
        // panel) must not end the process. Only an explicit exit carries a code.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    tracing::info!(code, "Ultron stopped");
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Started by hand: the orb shows itself for a moment and says how to call it. Started by Windows
/// nothing appears.
fn greet(app: AppHandle) {
    if !brain::is_connected(&app) {
        // Nothing works without an account: the panel says so and leads to the settings.
        agent::show_panel(&app);
        return;
    }
    overlay::show_for(&app, GREETING_TIME);
    tauri::async_runtime::spawn(async move {
        // The stage has to be loaded to show it.
        tokio::time::sleep(STAGE_LOADS).await;
        if !voice::is_active(&app) {
            let words = app_tools::greeting(&app);
            voice::caption(&app, words);
        }
    });
}

/// Logs a compact start-up health summary so the log file tells us what happened on the user's
/// desktop without needing interactive tools.
fn startup_self_check(app: &AppHandle) {
    let monitor_count = monitors::list(app).map(|list| list.len()).unwrap_or(0);
    let hotkey_summary: Vec<String> = hotkey::statuses(app)
        .into_iter()
        .map(|s| format!("{:?}={}({})", s.action, s.chord, s.registered))
        .collect();
    let overlay_problems = overlay::diag::report(app)
        .ok()
        .and_then(|v| {
            v.get("problems")
                .and_then(|p| p.as_array())
                .map(|a| a.len())
        })
        .unwrap_or(usize::MAX);
    tracing::info!(
        monitors = monitor_count,
        hotkeys = ?hotkey_summary,
        overlay_problems,
        language = settings::language(app).as_str(),
        "startup self-check complete"
    );
}

/// Frontend command: closes Ultron cleanly. Panel and settings windows.
#[tauri::command]
pub fn app_quit(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::AppQuit)?;
    tracing::info!("quit requested from window");
    app.exit(0);
    Ok(())
}

/// Logs go to stderr and to `%LOCALAPPDATA%\Ultron\logs\ultron.log`.
/// `ULTRON_LOG` takes a `tracing` filter, for example `debug` or `ultron=trace,info`.
///
/// Never log secrets, and never log what the user said or what is on their screen above
/// `debug` level.
fn init_logging() {
    let filter = EnvFilter::try_from_env("ULTRON_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer =
        open_log_file().map(|file| fmt::layer().with_ansi(false).with_writer(Mutex::new(file)));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(file_layer)
        .init();
}

fn open_log_file() -> Option<File> {
    let dir = paths::logs_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("ultron.log");
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(&path, dir.join("ultron.old.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}
