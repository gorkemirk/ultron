//! A spoken conversation: from the wake word (or the shortcut, or a click on the orb) until
//! nobody has said anything for a while.
//!
//! There are four ways to hold it. The stage window owns the microphone and the loudspeaker for
//! the three live ones, because only Chromium removes our own voice from the microphone; keys and
//! signalling stay here.
//! - Gemini Live over WebRTC, the best one.
//! - Gemini Live over a WebSocket (`bidi`), when WebRTC does not get through or its quota is used
//!   up: other models, other quotas.
//! - OpenAI's GPT-Live over WebRTC.
//! - The local way (`local`): speech recognition on this PC, any connected brain, a Windows
//!   voice. Works with every account, and is where a live session goes when it fails.
//!
//! What the live models say and want arrives as events (`events`).

mod bidi;
mod events;
mod local;

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::sync::mpsc;
use ultron_core::OrbLevels;
use ultron_core::chat::{Citation, MessageRole, ToolTrace};
use ultron_core::models::{ProviderId, VoiceBackendId};
use ultron_core::settings::UiLanguage;
use ultron_providers::CancellationToken;
use ultron_tools::catalog;
use ultron_voice::{
    CorruptionWatchdog, LiveSetupConfig, SILENCE_CLOSE_TIMEOUT, gemini_live, openai_live,
    parse_wav_pcm16,
};

use crate::brain::{self, BrainState};
use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError, IpcErrorCode};
use crate::orb::{CAPTION_EVENT, Caption, LEVELS_EVENT, Speaker};
use crate::overlay::stage;
use crate::prompts::{self, Style};
use crate::{agent, orb, overlay, settings, speech};

pub use local::{on_final, on_level, on_partial, on_worker_problem};

pub const VOICE_COMMAND_EVENT: &str = "voice:command";
pub const VOICE_AUDIO_OUT_EVENT: &str = "voice:audio_out";
pub const VOICE_DATA_SEND_EVENT: &str = "voice:data_send";
pub const VOICE_SPEAK_LOCAL_EVENT: &str = "voice:speak_local";

/// The model served over WebRTC. The others only speak through the WebSocket.
const WEBRTC_MODEL: &str = "gemini-live-1";
/// The local way needs longer: nothing is billed, and people think before they speak.
const LOCAL_SILENCE: Duration = Duration::from_secs(20);
/// Noise alone keeps a live session open for no longer than this.
const LONGEST_WITHOUT_WORDS: Duration = Duration::from_secs(45);
/// A microphone level that sounds like somebody talking.
const SPEECH_LEVEL: f32 = 0.16;
const PROBLEM_ON_SCREEN: Duration = Duration::from_secs(7);
const DELEGATE: &str = "delegate_task";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    GeminiRtc,
    OpenAiRtc,
    Bidi,
    Local,
}

impl Transport {
    /// The name the stage window knows it by.
    fn mode(self) -> &'static str {
        match self {
            Self::GeminiRtc => "gemini_webrtc",
            Self::OpenAiRtc => "openai_webrtc",
            Self::Bidi => "gemini_bidi",
            Self::Local => "cascaded",
        }
    }

    fn provider(self) -> Option<ProviderId> {
        match self {
            Self::GeminiRtc | Self::Bidi => Some(ProviderId::Gemini),
            Self::OpenAiRtc => Some(ProviderId::OpenAi),
            Self::Local => None,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct VoiceStartResult {
    pub mode: &'static str,
    pub model: String,
}

#[derive(Clone, Serialize)]
pub struct WebRtcNegotiation {
    pub session_id: String,
    pub answer_sdp: String,
    pub model: String,
    pub data_channel_label: &'static str,
}

#[derive(Clone, Serialize)]
struct VoiceCommand {
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
}

/// What goes to a WebSocket session.
enum Outbound {
    Microphone(Vec<u8>),
    Image {
        mime: &'static str,
        base64: String,
    },
    ToolResult {
        id: String,
        name: String,
        text: String,
    },
    Text(String),
}

struct Session {
    /// Tasks of an earlier session notice by this that it is over.
    number: u64,
    transport: Transport,
    model: String,
    cancel: CancellationToken,
    last_activity: Instant,
    last_words: Instant,
    to_bidi: Option<mpsc::Sender<Outbound>>,
    watchdog: CorruptionWatchdog,
    /// The line being said right now.
    user_text: String,
    reply_text: String,
    reply_id: Option<String>,
    /// Who speaks in a transcript that was announced by its id.
    speakers: HashMap<String, MessageRole>,
    /// Calls can be reported twice.
    handled: HashSet<String>,
    citations: Vec<Citation>,
    tools: Vec<ToolTrace>,
    /// Something somebody else wrote was read since the user last spoke.
    tainted: bool,
    /// Tool calls and delegated tasks going on.
    running: usize,
    /// The local way is thinking or speaking.
    busy: bool,
    /// Counts what the local voice was given to say.
    speech: u64,
}

#[derive(Default)]
struct Inner {
    session: Option<Session>,
    started: u64,
}

#[derive(Default)]
pub struct VoiceState(Mutex<Inner>);

impl VoiceState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn init(app: &AppHandle) {
    app.manage(VoiceState::default());
}

/// Looks at or changes the session going on. Nothing else may be locked inside `f`.
fn with<R>(app: &AppHandle, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    app.try_state::<VoiceState>()?
        .lock()
        .session
        .as_mut()
        .map(f)
}

/// The same for one certain session.
fn with_session<R>(app: &AppHandle, number: u64, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    with(app, |s| (s.number == number).then(|| f(s))).flatten()
}

pub fn is_active(app: &AppHandle) -> bool {
    with(app, |_| ()).is_some()
}

/// The way the user picked, or the local one when the account for it is missing.
fn pick_transport(app: &AppHandle) -> Result<(Transport, String), IpcError> {
    let prefs = settings::current(app).providers;
    let brain = app.state::<BrainState>();
    let has_key = |provider| matches!(brain.secrets.get_api_key(provider), Ok(Some(_)));
    match prefs.active_voice {
        VoiceBackendId::GeminiLive if has_key(ProviderId::Gemini) => {
            let model = prefs.gemini_live_model;
            if model == WEBRTC_MODEL {
                Ok((Transport::GeminiRtc, model))
            } else {
                Ok((Transport::Bidi, model))
            }
        }
        VoiceBackendId::OpenAiLive if has_key(ProviderId::OpenAi) => {
            Ok((Transport::OpenAiRtc, openai_live::DEFAULT_MODEL.to_owned()))
        }
        _ if brain::is_connected(app) => Ok((Transport::Local, "local".to_owned())),
        _ => Err(IpcError::not_connected(i18n::text(
            settings::language(app),
            Text::NotConnected,
        ))),
    }
}

/// Starts a conversation, or returns the one going on.
pub fn start(app: &AppHandle) -> Result<VoiceStartResult, IpcError> {
    let running = with(app, |s| VoiceStartResult {
        mode: s.transport.mode(),
        model: s.model.clone(),
    });
    if let Some(running) = running {
        return Ok(running);
    }
    let (transport, model) = pick_transport(app)?;
    if orb::muted(app) {
        orb::set_muted(app, false);
    }
    begin(app, transport, model.clone());
    Ok(VoiceStartResult {
        mode: transport.mode(),
        model,
    })
}

fn begin(app: &AppHandle, transport: Transport, model: String) {
    let cancel = agent::stop_token(app);
    let now = Instant::now();
    let number = {
        let voice = app.state::<VoiceState>();
        let mut inner = voice.lock();
        inner.started += 1;
        let number = inner.started;
        let previous = inner.session.replace(Session {
            number,
            transport,
            model: model.clone(),
            cancel: cancel.clone(),
            last_activity: now,
            last_words: now,
            to_bidi: None,
            watchdog: CorruptionWatchdog::default(),
            user_text: String::new(),
            reply_text: String::new(),
            reply_id: None,
            speakers: HashMap::new(),
            handled: HashSet::new(),
            citations: Vec::new(),
            tools: Vec::new(),
            tainted: false,
            running: 0,
            busy: false,
            speech: 0,
        });
        if let Some(previous) = previous {
            previous.cancel.cancel();
        }
        number
    };

    // The worker hears for the local way. During a live one it must not wake us again.
    let local = transport == Transport::Local;
    speech::set_dictation(app, local);
    speech::set_paused(app, !local);
    overlay::summon(app);
    orb::update_activity(app, |a| {
        a.listening = true;
        a.speaking = false;
        a.thinking = false;
    });
    if transport == Transport::Bidi {
        bidi::run(app, number, bidi_models(&model, true));
    }
    command(app, "start", Some(transport));
    watch_silence(app.clone(), number);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        // "Stop everything" ends the conversation too.
        cancel.cancelled().await;
        if with_session(&handle, number, |_| ()).is_some() {
            stop(&handle);
        }
    });
    tracing::info!(mode = transport.mode(), %model, "voice session started");
}

fn command(app: &AppHandle, action: &'static str, transport: Option<Transport>) {
    ipc::emit_to(
        app,
        stage::LABEL,
        VOICE_COMMAND_EVENT,
        VoiceCommand {
            action,
            mode: transport.map(Transport::mode),
        },
    );
}

/// Ends the session if there is one. Returns whether there was.
fn end(app: &AppHandle) -> bool {
    let session = {
        let voice = app.state::<VoiceState>();
        voice.lock().session.take()
    };
    let Some(mut session) = session else {
        return false;
    };
    session.cancel.cancel();
    // What was said until now stays in the conversation.
    let reply = std::mem::take(&mut session.reply_text);
    if !reply.trim().is_empty() {
        events::save_reply(app, &mut session, reply);
    }
    orb::update_activity(app, |a| {
        a.listening = false;
        a.speaking = false;
        a.thinking = false;
    });
    speech::set_dictation(app, false);
    speech::set_paused(app, false);
    command(app, "stop", None);
    true
}

/// Ends the conversation.
pub fn stop(app: &AppHandle) {
    if end(app) {
        tracing::info!("voice session ended");
        ipc::emit_to(app, stage::LABEL, CAPTION_EVENT, None::<Caption>);
    }
    overlay::release(app);
}

/// Ends the conversation and leaves the reason on the screen for a moment.
fn stop_with(app: &AppHandle, notice: String) {
    end(app);
    orb::flash_error(app);
    overlay::show_for(app, PROBLEM_ON_SCREEN);
    caption(app, notice);
}

/// A live session does not work. The conversation goes on the local way when a brain is
/// connected, so that calling Ultron never leads to nothing.
fn fail(app: &AppHandle, number: u64, why: &str) {
    let Some(transport) = with_session(app, number, |s| s.transport) else {
        return;
    };
    tracing::warn!(mode = transport.mode(), why, "voice does not work");
    let problem = Problem::read(why);
    let language = settings::language(app);
    let can_go_on =
        transport != Transport::Local && problem != Problem::Microphone && brain::is_connected(app);
    if !can_go_on {
        stop_with(app, i18n::text(language, problem.text()));
        return;
    }
    end(app);
    begin(app, Transport::Local, "local".to_owned());
    let key = match problem {
        Problem::Limit => Text::VoiceLimitLocal,
        _ => Text::VoiceFailedLocal,
    };
    caption(app, i18n::text(language, key));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    Limit,
    SignIn,
    Microphone,
    Connection,
}

impl Problem {
    fn read(why: &str) -> Self {
        let lower = why.to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
        if any(&[
            "429",
            "1011",
            "quota",
            "exhausted",
            "rate limit",
            "too_many",
        ]) {
            Self::Limit
        } else if any(&["notallowed", "notfounderror", "notreadable", "microphone"]) {
            Self::Microphone
        } else if any(&[
            "401",
            "403",
            "api key",
            "api_key",
            "unauthenticated",
            "permission_denied",
        ]) {
            Self::SignIn
        } else {
            Self::Connection
        }
    }

    fn text(self) -> Text {
        match self {
            Self::Limit => Text::VoiceLimit,
            Self::SignIn => Text::ErrorSignIn,
            Self::Microphone => Text::VoiceMicrophone,
            Self::Connection => Text::VoiceFailed,
        }
    }
}

fn bidi_models(preferred: &str, preferred_first: bool) -> Vec<String> {
    let mut models: Vec<String> = gemini_live::FALLBACK_MODELS
        .iter()
        .filter(|model| **model != preferred)
        .map(|model| (*model).to_owned())
        .collect();
    let at = if preferred_first { 0 } else { models.len() };
    models.insert(at, preferred.to_owned());
    models
}

/// Closes a session nobody uses: a live one bills every second it listens.
fn watch_silence(app: AppHandle, number: u64) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let over = with_session(&app, number, |s| {
                let limit = match s.transport {
                    Transport::Local => LOCAL_SILENCE,
                    _ => SILENCE_CLOSE_TIMEOUT,
                };
                s.running == 0
                    && !s.busy
                    && (s.last_activity.elapsed() >= limit
                        || s.last_words.elapsed() >= LONGEST_WITHOUT_WORDS)
            });
            match over {
                Some(false) => {}
                Some(true) => {
                    tracing::info!("nobody speaks any more");
                    stop(&app);
                    return;
                }
                None => return,
            }
        }
    });
}

// ---- What is shown and said ----

fn show_caption(app: &AppHandle, role: Speaker, text: String, is_final: bool) {
    ipc::emit_to(
        app,
        stage::LABEL,
        CAPTION_EVENT,
        Some(Caption {
            role,
            text,
            is_final,
        }),
    );
}

/// A line of Ultron's under the orb.
pub fn caption(app: &AppHandle, text: String) {
    show_caption(app, Speaker::Assistant, text, true);
}

/// Shows a line and reads it out, unless a conversation is going on.
pub fn announce(app: &AppHandle, text: &str) {
    caption(app, text.to_owned());
    if !is_active(app) {
        local::speak(app, text, 0);
    }
}

fn send_levels(app: &AppHandle, levels: OrbLevels) {
    ipc::emit_to(app, stage::LABEL, LEVELS_EVENT, levels.clamped());
}

// ---- What the live models get ----

fn language_code(app: &AppHandle) -> &'static str {
    match settings::language(app) {
        UiLanguage::Tr => "tr",
        UiLanguage::En => "en",
    }
}

/// Instructions for a session. Asks Windows about screens and windows: a blocking thread.
fn instructions(app: &AppHandle) -> String {
    let mut text = prompts::system(app, Style::Spoken);
    text.push_str("\n\n");
    text.push_str(&prompts::context());
    let recap = brain::recap(app);
    if !recap.is_empty() {
        text.push_str("\n\nWhat was said just before, for context only:\n");
        text.push_str(&recap);
    }
    text
}

async fn instructions_in_background(app: &AppHandle) -> String {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || instructions(&handle))
        .await
        .unwrap_or_default()
}

/// The quick tools, and one that hands longer work to the full agent.
fn live_tools(typed: bool) -> Vec<Value> {
    let delegate = json!({
        "name": DELEGATE,
        "description": "Hands a task of several steps (working in a program or a web page, sorting \
                        files, research) to the full agent, which works in the background and \
                        reports back to you. Describe the whole task with everything the user \
                        said about it. Say one short sentence, then keep talking normally.",
        "parameters": {
            "type": "object",
            "properties": {
                "task": { "type": "string", "description": "The complete task" }
            },
            "required": ["task"],
        },
    });
    catalog()
        .into_iter()
        .filter(|spec| spec.voice)
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "parameters": spec.parameters,
            })
        })
        .chain([delegate])
        .map(|mut tool| {
            if typed {
                tool["type"] = json!("function");
            }
            tool
        })
        .collect()
}

fn gemini_config(
    app: &AppHandle,
    model: String,
    instructions: String,
    typed: bool,
) -> LiveSetupConfig {
    LiveSetupConfig {
        model,
        system_instruction: instructions,
        voice_name: settings::current(app).providers.voice_name,
        language_code: language_code(app).to_owned(),
        enable_search: false,
        tools: live_tools(typed),
        resumption_handle: None,
    }
}

/// For the control channel: plays a WAV file into a WebSocket session as if it was spoken.
pub fn inject_wav_file(app: &AppHandle, path: &str) -> anyhow::Result<Value> {
    let wav = parse_wav_pcm16(&std::fs::read(path)?)?;
    let sender = with(app, |s| s.to_bidi.clone())
        .flatten()
        .ok_or_else(|| anyhow::anyhow!("no WebSocket voice session is open"))?;
    let chunk = (wav.sample_rate as usize / 50) * 2 * usize::from(wav.channels);
    let chunks: Vec<Vec<u8>> = wav
        .pcm16_le
        .chunks(chunk.max(640))
        .map(<[u8]>::to_vec)
        .collect();
    let count = chunks.len();
    tauri::async_runtime::spawn(async move {
        for chunk in chunks {
            if sender.send(Outbound::Microphone(chunk)).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    Ok(json!({ "injected_chunks": count, "sample_rate": wav.sample_rate }))
}

// ---- Commands ----

#[tauri::command]
pub async fn voice_start(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<VoiceStartResult, IpcError> {
    ipc::guard(&window, Command::VoiceStart)?;
    start(&app)
}

#[tauri::command]
pub async fn voice_stop(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::VoiceStop)?;
    stop(&app);
    Ok(())
}

/// The stage could not connect over WebRTC: the WebSocket takes over.
#[tauri::command]
pub async fn voice_fallback_bidi(window: WebviewWindow, app: AppHandle) -> Result<(), IpcError> {
    ipc::guard(&window, Command::VoiceFallbackBidi)?;
    let number = with(&app, |s| {
        s.transport = Transport::Bidi;
        s.last_activity = Instant::now();
        s.number
    })
    .ok_or_else(|| IpcError::invalid("no voice session is open"))?;
    // WebRTC just failed with the picked model: the others first.
    let preferred = settings::current(&app).providers.gemini_live_model;
    bidi::run(&app, number, bidi_models(&preferred, false));
    Ok(())
}

#[tauri::command]
pub async fn voice_negotiate_webrtc(
    window: WebviewWindow,
    app: AppHandle,
    offer_sdp: String,
) -> Result<WebRtcNegotiation, IpcError> {
    ipc::guard(&window, Command::VoiceNegotiateWebRtc)?;
    let (transport, model) = with(&app, |s| {
        s.last_activity = Instant::now();
        (s.transport, s.model.clone())
    })
    .ok_or_else(|| IpcError::invalid("no voice session is open"))?;
    let provider = transport
        .provider()
        .ok_or_else(|| IpcError::invalid("this session does not use WebRTC"))?;
    let key = app
        .state::<BrainState>()
        .secrets
        .get_api_key(provider)
        .map_err(|e| IpcError::internal("could not read the key", &e))?
        .ok_or_else(|| IpcError::not_connected("there is no key for this voice"))?;
    let instructions = instructions_in_background(&app).await;
    let refused = |error: String| {
        tracing::warn!(mode = transport.mode(), %error, "WebRTC was refused");
        IpcError::new(IpcErrorCode::Unavailable, error)
    };

    let negotiated = if transport == Transport::OpenAiRtc {
        let picked = settings::current(&app).providers.voice_name;
        let voice = openai_live::TURKISH_VOICES
            .iter()
            .copied()
            .find(|voice| *voice == picked)
            .unwrap_or(openai_live::TURKISH_VOICES[0]);
        let answer =
            openai_live::negotiate_webrtc(key.expose(), &model, voice, &instructions, &offer_sdp)
                .await
                .map_err(|e| refused(e.to_string()))?;
        WebRtcNegotiation {
            session_id: answer.session_id,
            answer_sdp: answer.answer_sdp,
            model: answer.model,
            data_channel_label: "oai-events",
        }
    } else {
        let config = gemini_config(&app, model, instructions, true);
        let answer = gemini_live::negotiate_webrtc(key.expose(), &config, &offer_sdp)
            .await
            .map_err(|e| refused(e.to_string()))?;
        WebRtcNegotiation {
            session_id: answer.interaction_id,
            answer_sdp: answer.answer_sdp,
            model: answer.model,
            data_channel_label: "events",
        }
    };
    with(&app, |s| s.last_activity = Instant::now());
    tracing::info!(model = %negotiated.model, "voice connected over WebRTC");
    Ok(negotiated)
}

/// Microphone sound for a WebSocket session.
#[tauri::command]
pub fn voice_push_pcm(
    window: WebviewWindow,
    app: AppHandle,
    pcm16k_b64: String,
    rms: f32,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::VoicePushPcm)?;
    let sound = BASE64
        .decode(pcm16k_b64.as_bytes())
        .map_err(|e| IpcError::invalid(format!("not base64: {e}")))?;
    let sender = with(&app, |s| {
        if rms > SPEECH_LEVEL {
            s.last_activity = Instant::now();
        }
        s.to_bidi.clone()
    })
    .flatten();
    if let Some(sender) = sender {
        // Full means the connection is slower than speech: old sound is worth nothing.
        let _ = sender.try_send(Outbound::Microphone(sound));
    }
    send_levels(
        &app,
        OrbLevels {
            mic: rms,
            ..OrbLevels::default()
        },
    );
    Ok(())
}

#[tauri::command]
pub fn voice_report_levels(
    window: WebviewWindow,
    app: AppHandle,
    levels: OrbLevels,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::VoiceReportLevels)?;
    let levels = levels.clamped();
    with(&app, |s| {
        if levels.voice > 0.04 {
            s.last_activity = Instant::now();
            s.last_words = Instant::now();
        } else if levels.mic > SPEECH_LEVEL {
            s.last_activity = Instant::now();
        }
    });
    send_levels(&app, levels);
    Ok(())
}

/// Something arrived on the data channel, or the stage reports about itself (`local.*`).
#[tauri::command]
pub fn voice_relay_event(
    window: WebviewWindow,
    app: AppHandle,
    event_json: String,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::VoiceRelayEvent)?;
    let event: Value = serde_json::from_str(&event_json)
        .map_err(|_| IpcError::invalid("the event is not JSON"))?;
    match events::kind(&event) {
        "local.tts.done" => local::spoken(&app, event["seq"].as_u64().unwrap_or(0)),
        "local.failed" => {
            if let Some(number) = with(&app, |s| s.number) {
                fail(&app, number, event["message"].as_str().unwrap_or_default());
            }
        }
        _ => events::on_channel_event(&app, &event),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_recognised() {
        let limit = "Gemini Live returned status 429: RESOURCE_EXHAUSTED";
        assert_eq!(Problem::read(limit), Problem::Limit);
        assert_eq!(
            Problem::read("NotAllowedError: Permission denied"),
            Problem::Microphone
        );
        assert_eq!(Problem::read("status 401: bad"), Problem::SignIn);
        assert_eq!(Problem::read("ICE failed"), Problem::Connection);
    }

    #[test]
    fn every_model_is_tried_once() {
        let first = bidi_models("gemini-4-live", true);
        assert_eq!(first[0], "gemini-4-live");
        assert_eq!(first.len(), 3);
        let last = bidi_models("gemini-live-1", false);
        assert_eq!(last.last().map(String::as_str), Some("gemini-live-1"));
        assert_eq!(last.len(), 3);
    }

    #[test]
    fn live_models_get_the_quick_tools_and_the_delegate() {
        let tools = live_tools(true);
        assert!(tools.iter().all(|tool| tool["type"] == "function"));
        let names: Vec<_> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"open_app"));
        assert!(names.contains(&DELEGATE));
        assert!(live_tools(false)[0].get("type").is_none());
    }
}
