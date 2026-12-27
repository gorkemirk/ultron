//! Gemini Live over a WebSocket. The stage plays the sound and records the microphone, both
//! pass through here.

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;
use ultron_core::chat::MessageRole;
use ultron_core::models::ProviderId;
use ultron_voice::gemini_live::{BidiReader, BidiWriter};
use ultron_voice::{BidiEvent, BidiSession, LiveSetupConfig};

use super::events::{self, LiveCall};
use super::{Outbound, VOICE_AUDIO_OUT_EVENT, command, fail, gemini_config, with_session};
use crate::brain::BrainState;
use crate::overlay::stage;
use crate::{ipc, orb};

const SETUP_TIME: Duration = Duration::from_secs(8);
/// How often a session is renewed before the connection counts as broken.
const RENEWALS: u32 = 4;

#[derive(Clone, Serialize)]
struct AudioOut {
    pcm24k_b64: String,
}

struct Connection {
    reader: BidiReader,
    writer: BidiWriter,
    /// What came with the confirmation of the setup.
    first: Vec<BidiEvent>,
}

/// Why a connection ended.
enum End {
    /// The user, the silence or another session ended it.
    Stopped,
    /// The server wants a new connection, or the sound went bad.
    Renew,
    Lost(String),
}

/// Runs the connection of a session in the background, trying the models in order.
pub(super) fn run(app: &AppHandle, number: u64, models: Vec<String>) {
    let (sender, outbound) = mpsc::channel(64);
    let Some(cancel) = with_session(app, number, |s| {
        s.to_bidi = Some(sender);
        s.cancel.clone()
    }) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let work = keep_connected(&app, number, models, outbound);
        tokio::select! {
            () = cancel.cancelled() => {}
            result = work => {
                if let Err(why) = result {
                    fail(&app, number, &why);
                }
            }
        }
    });
}

async fn keep_connected(
    app: &AppHandle,
    number: u64,
    mut models: Vec<String>,
    mut outbound: mpsc::Receiver<Outbound>,
) -> Result<(), String> {
    let key = app
        .state::<BrainState>()
        .secrets
        .get_api_key(ProviderId::Gemini)
        .ok()
        .flatten()
        .ok_or("there is no Gemini API key")?;
    let instructions = super::instructions_in_background(app).await;
    let mut resume: Option<String> = None;
    let mut renewals = 0;
    loop {
        let mut connected = None;
        let mut why = "no model is available".to_owned();
        for model in &models {
            let mut config = gemini_config(app, model.clone(), instructions.clone(), false);
            config.resumption_handle = resume.clone();
            match connect(key.expose(), &config).await {
                Ok(connection) => {
                    connected = Some((model.clone(), connection));
                    break;
                }
                Err(error) => {
                    tracing::warn!(%model, %error, "a live model did not answer");
                    why = error;
                }
            }
        }
        let Some((model, connection)) = connected else {
            if resume.take().is_some() {
                // The old state may be gone. A fresh session is better than none.
                continue;
            }
            return Err(why);
        };
        tracing::info!(%model, renewals, "voice connected over the WebSocket");
        with_session(app, number, |s| {
            s.model.clone_from(&model);
            s.last_activity = Instant::now();
            s.watchdog.reset();
        });
        // The handle belongs to this model.
        models = vec![model];
        match serve(app, number, connection, &mut outbound, &mut resume).await {
            End::Stopped => return Ok(()),
            End::Lost(why) if renewals >= RENEWALS => return Err(why),
            End::Renew | End::Lost(_) => {
                renewals += 1;
                if renewals > RENEWALS {
                    return Err("the voice connection keeps breaking".to_owned());
                }
                tracing::info!(renewals, "the voice connection is renewed");
            }
        }
    }
}

/// Connects and waits until the server accepted the setup: a used-up quota shows only then.
async fn connect(key: &str, config: &LiveSetupConfig) -> Result<Connection, String> {
    let work = async {
        let session = BidiSession::connect(key, config)
            .await
            .map_err(|e| e.to_string())?;
        let (mut reader, writer) = session.split();
        match reader.next_events().await {
            Ok(Some(first)) => Ok(Connection {
                reader,
                writer,
                first,
            }),
            Ok(None) => Err("the server closed the session at once".to_owned()),
            Err(error) => Err(error.to_string()),
        }
    };
    tokio::time::timeout(SETUP_TIME, work)
        .await
        .map_err(|_| "the server did not answer in time".to_owned())?
}

async fn serve(
    app: &AppHandle,
    number: u64,
    connection: Connection,
    outbound: &mut mpsc::Receiver<Outbound>,
    resume: &mut Option<String>,
) -> End {
    let Connection {
        mut reader,
        mut writer,
        first,
    } = connection;
    for event in first {
        if let Some(end) = on_event(app, number, event, resume) {
            return end;
        }
    }
    // Side by side: sending a picture must not hold up the sound that arrives.
    let read = async {
        loop {
            match reader.next_events().await {
                Ok(Some(events)) => {
                    for event in events {
                        if let Some(end) = on_event(app, number, event, resume) {
                            return end;
                        }
                    }
                }
                Ok(None) => return End::Renew,
                Err(error) => return End::Lost(error.to_string()),
            }
        }
    };
    let write = async {
        while let Some(message) = outbound.recv().await {
            let sent = match message {
                Outbound::Microphone(sound) => writer.send_pcm16k(&sound).await,
                Outbound::Image { mime, base64 } => writer.send_image(mime, &base64).await,
                Outbound::ToolResult { id, name, text } => {
                    let result = json!({ "output": text });
                    writer
                        .send_tool_response(&id, &name, result, "WHEN_IDLE")
                        .await
                }
                Outbound::Text(text) => writer.send_text_turn(&text).await,
            };
            if let Err(error) = sent {
                return End::Lost(error.to_string());
            }
        }
        End::Stopped
    };
    let end = tokio::select! {
        end = read => end,
        end = write => end,
    };
    writer.close().await;
    end
}

fn on_event(
    app: &AppHandle,
    number: u64,
    event: BidiEvent,
    resume: &mut Option<String>,
) -> Option<End> {
    match event {
        BidiEvent::SetupComplete => {}
        BidiEvent::AudioOut { pcm24k_le } => {
            let Some(garbled) = with_session(app, number, |s| {
                s.last_activity = Instant::now();
                s.watchdog.on_audio_chunk(Instant::now(), pcm24k_le.len())
            }) else {
                return Some(End::Stopped);
            };
            if garbled {
                tracing::warn!("sound without words: the voice is garbled");
                command(app, "flush", None);
                return Some(End::Renew);
            }
            orb::update_activity(app, |a| a.speaking = true);
            let sound = AudioOut {
                pcm24k_b64: BASE64.encode(&pcm24k_le),
            };
            ipc::emit_to(app, stage::LABEL, VOICE_AUDIO_OUT_EVENT, sound);
        }
        BidiEvent::InputTranscript { text, is_final } => {
            events::heard(app, MessageRole::User, &text, is_final);
        }
        BidiEvent::OutputTranscript { text, is_final } => {
            events::heard(app, MessageRole::Assistant, &text, is_final);
        }
        BidiEvent::Interrupted => {
            events::finish_reply(app);
            command(app, "flush", None);
        }
        BidiEvent::TurnComplete => events::finish_reply(app),
        BidiEvent::SessionResumption { handle, resumable } => {
            if resumable {
                *resume = Some(handle);
            }
        }
        BidiEvent::GoAway { time_left } => {
            tracing::info!(?time_left, "the server will close the voice connection");
            return Some(End::Renew);
        }
        BidiEvent::ToolCall { id, name, args } => events::on_call(app, LiveCall { id, name, args }),
    }
    None
}
