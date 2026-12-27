//! The app side of `ultron ctl`: a named-pipe server inside the main process.

use serde_json::{Value, json};
use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

use super::{Command, MAX_LINE, PanelAction, Request, StateArg, pipe_name};
use crate::{orb, overlay, panel, settings_window};

/// Starts serving in the background. Failing to open the pipe only disables the channel.
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = serve(app).await {
            tracing::warn!(%error, "the ctl channel is not available");
        }
    });
}

async fn serve(app: AppHandle) -> std::io::Result<()> {
    let name = pipe_name();
    // `first_pipe_instance` fails if some other process already owns this pipe name, so we
    // never end up sharing the name with a stranger.
    let mut listener = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&name)?;
    tracing::info!(pipe = %name, "ctl channel open");

    loop {
        listener.connect().await?;
        let next = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&name)?;
        let connected = std::mem::replace(&mut listener, next);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = session(connected, app).await {
                tracing::debug!(%error, "ctl session ended with an error");
            }
        });
    }
}

async fn session(pipe: NamedPipeServer, app: AppHandle) -> std::io::Result<()> {
    let (reader, mut writer) = tokio::io::split(pipe);
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();

    loop {
        line.clear();
        // One byte more than the limit, so that "exactly at the limit" and "too long" differ.
        let read = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
            .await?;
        if read == 0 {
            return Ok(());
        }
        if line.len() > MAX_LINE {
            write_reply(&mut writer, &failure("request too long")).await?;
            return Ok(());
        }

        let command = parse(&line);
        let quit = matches!(command, Ok(Command::Quit));
        let reply = match command {
            Ok(command) => {
                let app = app.clone();
                // Commands call Tauri and Win32 functions that wait for the main thread.
                match tauri::async_runtime::spawn_blocking(move || execute(&app, command)).await {
                    Ok(Ok(result)) => json!({ "ok": true, "result": result }),
                    Ok(Err(error)) => failure(&format!("{error:#}")),
                    Err(error) => failure(&format!("the command crashed: {error}")),
                }
            }
            Err(error) => failure(&error),
        };
        write_reply(&mut writer, &reply).await?;

        if quit {
            app.exit(0);
            return Ok(());
        }
    }
}

fn parse(line: &[u8]) -> Result<Command, String> {
    let request: Request =
        serde_json::from_slice(line).map_err(|error| format!("malformed request: {error}"))?;
    Command::parse(&request.args)
}

fn execute(app: &AppHandle, command: Command) -> anyhow::Result<Value> {
    Ok(match command {
        Command::Ping => json!({
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "debug": cfg!(debug_assertions),
        }),
        Command::State(arg) => {
            match arg {
                StateArg::Query => {}
                StateArg::Auto => orb::set_ctl_override(app, None),
                StateArg::Pin(next) => orb::set_ctl_override(app, Some(next)),
            }
            json!({
                "state": orb::state(app),
                "override": orb::ctl_override(app),
            })
        }
        Command::Panel(action) => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || match action {
                PanelAction::Show => panel::show(&handle),
                PanelAction::Hide => panel::hide(&handle),
                PanelAction::Toggle => panel::toggle(&handle),
            });
            json!({ "visible": panel::is_visible(app) })
        }
        Command::Settings(section) => {
            settings_window::open(app, section);
            json!({ "opened": true })
        }
        Command::VoiceInject(path) => crate::voice::inject_wav_file(app, &path)?,
        Command::DiagOverlay => overlay::diag::report(app)?,
        Command::CaptureExclusion(excluded) => {
            overlay::set_capture_exclusion(app, excluded)?;
            json!({ "capture_exclusion": excluded })
        }
        Command::Monitor(index) => {
            let placement = overlay::move_to_monitor(app, index)?;
            json!({ "stage": placement.stage, "hit": placement.hit, "scale": placement.scale })
        }
        Command::Raise => {
            overlay::raise(app)?;
            json!({ "raised": true })
        }
        Command::Quit => json!({ "quitting": true }),
    })
}

fn failure(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

async fn write_reply<W>(writer: &mut W, reply: &Value) -> std::io::Result<()>
where
    W: AsyncWriteExt + Unpin,
{
    let mut bytes = serde_json::to_vec(reply)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await
}
