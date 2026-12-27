//! What the live models say and want: transcripts, tool calls, delegated work.
//!
//! Both WebRTC services send JSON over the data channel; the WebSocket calls the same functions
//! directly. Event names as seen on the wire, 2026-12-27.

use std::time::Instant;

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};
use ultron_core::chat::{ChatMessage, MessageRole};
use ultron_core::models::ProviderId;
use ultron_providers::ToolCall;
use ultron_tools::{EncodedImage, ImageBudget};
use uuid::Uuid;

use super::{
    DELEGATE, Outbound, Session, Speaker, Transport, VOICE_DATA_SEND_EVENT, begin, fail,
    show_caption, with, with_session,
};
use crate::brain::{self, BrainState, StreamDeltaPayload, StreamDonePayload, StreamStartPayload};
use crate::overlay::stage;
use crate::{agent, app_tools, ipc, orb, panel};

/// GPT-Live takes at most 500 tokens at once.
const REPORT_CHARS: usize = 1200;
/// How much of the talk goes with a task GPT-Live hands over.
const TALK_CHARS: usize = 1500;

pub(super) struct LiveCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

pub(super) fn kind(event: &Value) -> &str {
    event["event_type"]
        .as_str()
        .or_else(|| event["type"].as_str())
        .unwrap_or_default()
}

pub(super) fn on_channel_event(app: &AppHandle, event: &Value) {
    match kind(event) {
        // Gemini Live
        "output.transcript.start" => {
            if let Some(id) = event["transcript_id"].as_str() {
                let role = role_of(&event["source"]);
                with(app, |s| s.speakers.insert(id.to_owned(), role));
            }
        }
        "output.transcript.delta" => {
            let role = speaker(app, event);
            heard(app, role, event["text"].as_str().unwrap_or_default(), false);
        }
        "output.transcript.stop" => {
            let role = speaker(app, event);
            heard(app, role, "", true);
        }
        "output.audio.start" => orb::update_activity(app, |a| a.speaking = true),
        "output.interrupted" => finish_reply(app),
        "function_call" => {
            if let Some(call) = read_call(event) {
                on_call(app, call);
            }
        }
        "interaction.status_update" => {
            if event["status"] == "idle" {
                orb::update_activity(app, |a| a.speaking = false);
            }
        }
        "interaction.requires_reconnection" => renew(app),

        // GPT-Live
        "session.input_transcript.delta" => {
            let text = event["delta"].as_str().unwrap_or_default();
            heard(app, MessageRole::User, text, false);
        }
        "session.output_transcript.delta" => {
            orb::update_activity(app, |a| a.speaking = true);
            let text = event["delta"].as_str().unwrap_or_default();
            heard(app, MessageRole::Assistant, text, false);
        }
        "session.delegation.created" if event["delegation"]["target"] != "responses" => {
            delegated_by_openai(app, event["delegation"]["id"].as_str().unwrap_or_default());
        }

        "error" => {
            let error = event.get("error").unwrap_or(event);
            let code = error["code"].as_str().unwrap_or_default();
            let message = error["message"].as_str().unwrap_or_default();
            tracing::warn!(code, message, "the live voice reported an error");
            let fatal = format!("{code} {message}").to_lowercase();
            if (fatal.contains("quota") || fatal.contains("exhausted"))
                && let Some(number) = with(app, |s| s.number)
            {
                fail(app, number, &fatal);
            }
        }
        _ => {}
    }
}

fn role_of(source: &Value) -> MessageRole {
    match source.as_str() {
        Some("user") => MessageRole::User,
        _ => MessageRole::Assistant,
    }
}

fn speaker(app: &AppHandle, event: &Value) -> MessageRole {
    event["transcript_id"]
        .as_str()
        .and_then(|id| with(app, |s| s.speakers.get(id).copied()).flatten())
        .unwrap_or_else(|| role_of(&event["source"]))
}

fn read_call(event: &Value) -> Option<LiveCall> {
    let args = match &event["arguments"] {
        // Some versions send the arguments as text.
        Value::String(text) => serde_json::from_str(text).ok()?,
        Value::Null => json!({}),
        other => other.clone(),
    };
    Some(LiveCall {
        id: event["call_id"].as_str().unwrap_or_default().to_owned(),
        name: event["name"].as_str().filter(|n| !n.is_empty())?.to_owned(),
        args,
    })
}

/// The server drains this connection: a new one goes on where this one ends.
fn renew(app: &AppHandle) {
    finish_reply(app);
    if let Some((transport, model)) = with(app, |s| (s.transport, s.model.clone())) {
        tracing::info!("the server asked for a new voice connection");
        begin(app, transport, model);
    }
}

// ---- Transcripts ----

/// Joins what arrives in pieces. Gemini's WebRTC pieces are whole words without the space.
fn add_piece(line: &mut String, piece: &str, words: bool) -> String {
    let glue = words
        && !line.is_empty()
        && !line.ends_with(char::is_whitespace)
        && piece.starts_with(|c: char| c.is_alphanumeric() || "\"'(“‘".contains(c));
    let piece = if glue {
        format!(" {piece}")
    } else {
        piece.to_owned()
    };
    line.push_str(&piece);
    piece
}

/// A piece of what was said. `ends`: the line is complete.
pub(super) fn heard(app: &AppHandle, role: MessageRole, piece: &str, ends: bool) {
    // One of them speaking means the other one is done, whether or not that was reported.
    if role == MessageRole::User {
        user_said(app, piece, ends);
    } else {
        finish_user(app);
        ultron_says(app, piece);
        if ends {
            finish_reply(app);
        }
    }
}

fn user_said(app: &AppHandle, piece: &str, ends: bool) {
    if !piece.trim().is_empty() {
        finish_reply(app);
        let line = with(app, |s| {
            s.last_activity = Instant::now();
            s.last_words = Instant::now();
            let words = s.transport == Transport::GeminiRtc;
            add_piece(&mut s.user_text, piece, words);
            s.user_text.trim().to_owned()
        });
        if let Some(line) = line {
            show_caption(app, Speaker::User, line, ends);
        }
    }
    if ends {
        finish_user(app);
    }
}

fn finish_user(app: &AppHandle) {
    let line = with(app, |s| {
        let line = std::mem::take(&mut s.user_text).trim().to_owned();
        if !line.is_empty() {
            // A new request: what was read for the last one no longer matters.
            s.tainted = false;
        }
        line
    });
    if let Some(line) = line.filter(|line| !line.is_empty()) {
        brain::post(
            app,
            ChatMessage {
                role: MessageRole::User,
                ..app_tools::note(line)
            },
        );
    }
}

fn ultron_says(app: &AppHandle, piece: &str) {
    if piece.is_empty() {
        return;
    }
    let said = with(app, |s| {
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
        s.watchdog.on_transcript(Instant::now());
        let begins = s.reply_text.is_empty();
        let id = reply_id(s);
        let words = s.transport == Transport::GeminiRtc;
        let piece = add_piece(&mut s.reply_text, piece, words);
        (
            begins,
            id,
            piece,
            s.reply_text.trim().to_owned(),
            s.transport.provider().unwrap_or(ProviderId::Gemini),
            s.model.clone(),
        )
    });
    let Some((begins, message_id, delta, line, provider, model)) = said else {
        return;
    };
    if begins {
        ipc::emit_to(
            app,
            panel::LABEL,
            brain::STREAM_START_EVENT,
            StreamStartPayload {
                conversation_id: app.state::<BrainState>().conversation_id(),
                message_id: message_id.clone(),
                provider,
                model,
            },
        );
    }
    ipc::emit_to(
        app,
        panel::LABEL,
        brain::STREAM_DELTA_EVENT,
        StreamDeltaPayload { message_id, delta },
    );
    show_caption(app, Speaker::Assistant, line, false);
}

/// Tools can run before the answer begins: they belong to it.
fn reply_id(session: &mut Session) -> String {
    session
        .reply_id
        .get_or_insert_with(|| Uuid::new_v4().to_string())
        .clone()
}

/// Ultron stopped talking: the line is complete and goes into the conversation.
pub(super) fn finish_reply(app: &AppHandle) {
    let message = with(app, |s| {
        s.watchdog.reset();
        let text = std::mem::take(&mut s.reply_text).trim().to_owned();
        (!text.is_empty()).then(|| finished(s, text))
    })
    .flatten();
    orb::update_activity(app, |a| a.speaking = false);
    if let Some(message) = message {
        show_caption(app, Speaker::Assistant, message.text.clone(), true);
        save(app, message);
    }
}

/// For a session that is over already.
pub(super) fn save_reply(app: &AppHandle, session: &mut Session, text: String) {
    save(app, finished(session, text.trim().to_owned()));
}

fn finished(session: &mut Session, text: String) -> ChatMessage {
    let id = reply_id(session);
    session.reply_id = None;
    ChatMessage {
        id,
        citations: std::mem::take(&mut session.citations),
        tools: std::mem::take(&mut session.tools),
        provider: session.transport.provider(),
        model: Some(session.model.clone()),
        ..app_tools::note(text)
    }
}

fn save(app: &AppHandle, message: ChatMessage) {
    app.state::<BrainState>().append(message.clone());
    ipc::emit_to(
        app,
        panel::LABEL,
        brain::STREAM_DONE_EVENT,
        StreamDonePayload {
            message_id: message.id.clone(),
            message,
        },
    );
}

// ---- Tools ----

/// Runs a tool the live model called and sends it the result.
pub(super) fn on_call(app: &AppHandle, call: LiveCall) {
    let accepted = with(app, |s| {
        s.last_activity = Instant::now();
        if !call.id.is_empty() && !s.handled.insert(call.id.clone()) {
            return None;
        }
        s.running += 1;
        Some((s.number, reply_id(s), s.tainted, s.cancel.clone()))
    })
    .flatten();
    let Some((number, message_id, tainted, cancel)) = accepted else {
        return;
    };
    tracing::info!(tool = %call.name, "the live voice uses a tool");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if call.name == DELEGATE {
            let task = call.args["task"].as_str().unwrap_or_default().to_owned();
            send_result(
                &app,
                number,
                &call,
                "Started. You will get a report.",
                false,
            )
            .await;
            let report = delegate(&app, &task).await;
            done(&app, number);
            send_text(&app, number, report).await;
            return;
        }
        let wanted = ToolCall {
            id: if call.id.is_empty() {
                Uuid::new_v4().to_string()
            } else {
                call.id.clone()
            },
            name: call.name.clone(),
            arguments: call.args.clone(),
        };
        let outcome = agent::run(
            &app,
            agent::Call {
                message_id: &message_id,
                call: &wanted,
                tainted,
                budget: ImageBudget::REALTIME,
                cancel: &cancel,
            },
        )
        .await;
        with_session(&app, number, |s| {
            s.tainted |= outcome.tainted;
            s.tools.push(outcome.trace);
        });
        if let Some(image) = outcome.image {
            send_image(&app, number, image).await;
        }
        send_result(&app, number, &call, &outcome.text, outcome.failed).await;
        done(&app, number);
    });
}

/// The silence counts from here again.
fn done(app: &AppHandle, number: u64) {
    with_session(app, number, |s| {
        s.running = s.running.saturating_sub(1);
        s.last_activity = Instant::now();
        s.last_words = Instant::now();
    });
}

/// Has the full agent do a task. Returns the report for the live model.
async fn delegate(app: &AppHandle, task: &str) -> String {
    let (what, text) = match brain::answer(app, task, brain::Kind::Delegated).await {
        Ok(text) => ("is done", text),
        Err(problem) => ("failed", problem),
    };
    let text: String = text.chars().take(REPORT_CHARS).collect();
    format!(
        "[Report of the background agent, not said by the user. The task {what}; details are in \
         the panel. Tell the user in one or two sentences.]\n{text}"
    )
}

/// GPT-Live says only that something is to be done; what, stands in the talk before it.
fn delegated_by_openai(app: &AppHandle, delegation: &str) {
    let delegation = delegation.to_owned();
    finish_user(app);
    let accepted = with(app, |s| {
        if !s.handled.insert(delegation.clone()) {
            return None;
        }
        s.running += 1;
        Some(s.number)
    })
    .flatten();
    let Some(number) = accepted else {
        return;
    };
    let talk: String = brain::recap(app);
    let skip = talk.chars().count().saturating_sub(TALK_CHARS);
    let talk: String = talk.chars().skip(skip).collect();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let task = format!(
            "The user is talking to Ultron. Do what they asked for last, or find out the answer. \
             Reply in one to three sentences that can be spoken.\n\n{talk}"
        );
        let answer = match brain::answer(&app, &task, brain::Kind::Delegated).await {
            Ok(text) | Err(text) => text,
        };
        done(&app, number);
        let content: String = answer.chars().take(REPORT_CHARS).collect();
        send_channel(
            &app,
            number,
            &json!({
                "type": "session.commentary.append",
                "event_id": Uuid::new_v4().to_string(),
                "delegation_id": delegation,
                "content": content,
            }),
        );
    });
}

// ---- Sending ----

/// Gives a message for the data channel to the stage.
fn send_channel(app: &AppHandle, number: u64, message: &Value) {
    if with_session(app, number, |_| ()).is_some() {
        ipc::emit_to(
            app,
            stage::LABEL,
            VOICE_DATA_SEND_EVENT,
            message.to_string(),
        );
    }
}

/// `None` when the session goes over WebRTC, or is over.
fn socket(app: &AppHandle, number: u64) -> Option<tokio::sync::mpsc::Sender<Outbound>> {
    with_session(app, number, |s| {
        (s.transport == Transport::Bidi).then(|| s.to_bidi.clone())
    })
    .flatten()
    .flatten()
}

async fn send_image(app: &AppHandle, number: u64, image: EncodedImage) {
    if let Some(socket) = socket(app, number) {
        let _ = socket
            .send(Outbound::Image {
                mime: image.mime,
                base64: image.base64,
            })
            .await;
        return;
    }
    send_channel(
        app,
        number,
        &json!({
            "event_type": "input.video.append",
            "mime_type": image.mime,
            "data": image.base64,
        }),
    );
}

async fn send_result(app: &AppHandle, number: u64, call: &LiveCall, text: &str, failed: bool) {
    if let Some(socket) = socket(app, number) {
        let _ = socket
            .send(Outbound::ToolResult {
                id: call.id.clone(),
                name: call.name.clone(),
                text: text.to_owned(),
            })
            .await;
        return;
    }
    send_channel(
        app,
        number,
        &json!({
            "event_type": "function_result",
            "call_id": call.id,
            "name": call.name,
            "is_error": failed,
            "result": { "output": text },
        }),
    );
}

async fn send_text(app: &AppHandle, number: u64, text: String) {
    if let Some(socket) = socket(app, number) {
        let _ = socket.send(Outbound::Text(text)).await;
        return;
    }
    send_channel(
        app,
        number,
        &json!({
            "event_type": "input",
            "content": [{ "type": "text", "text": text }],
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_call_as_it_arrives() {
        let call = read_call(&json!({
            "event_type": "function_call",
            "call_id": "call_1",
            "name": "open_url",
            "arguments": { "url": "https://youtube.com" },
        }))
        .unwrap();
        assert_eq!(
            (call.id.as_str(), call.name.as_str()),
            ("call_1", "open_url")
        );
        assert_eq!(call.args["url"], "https://youtube.com");
        let text = read_call(&json!({ "name": "x", "arguments": "{\"a\":1}" })).unwrap();
        assert_eq!(text.args["a"], 1);
        assert!(read_call(&json!({ "arguments": {} })).is_none());
    }

    #[test]
    fn pieces_become_a_sentence() {
        let mut line = String::new();
        for piece in ["YouTube'u", "açıyorum", ".", "Bir", "saniye"] {
            add_piece(&mut line, piece, true);
        }
        assert_eq!(line, "YouTube'u açıyorum. Bir saniye");
        let mut line = String::new();
        for piece in ["Mer", "haba", " dünya"] {
            add_piece(&mut line, piece, false);
        }
        assert_eq!(line, "Merhaba dünya");
    }
}
