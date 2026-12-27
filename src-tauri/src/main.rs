//! Ultron: one exe, several roles (see `roles.rs`).

// A release build is a GUI program: no console window flashes up at sign-in.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agent;
mod app;
mod app_tools;
mod brain;
mod bridge;
mod ctl;
mod frontend_log;
mod hotkey;
mod i18n;
mod install;
mod ipc;
mod links;
mod monitors;
mod orb;
mod overlay;
mod panel;
mod prompts;
mod reminders;
mod roles;
mod settings;
mod settings_window;
mod speech;
mod tray;
mod update;
mod voice;
mod win32;

use std::process::ExitCode;

use roles::Role;

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());

    match Role::from_args(args) {
        Role::App(options) => app::run(options),
        Role::Ctl(args) => ctl::client::run(&args),
        Role::SpeechWorker => match ultron_speech::run_stdio_worker() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ultron --speech-worker: {error}");
                ExitCode::FAILURE
            }
        },
        Role::Mcp => match ultron_bridge::mcp_server::run_proxy() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ultron --mcp: {error}");
                ExitCode::FAILURE
            }
        },
    }
}
