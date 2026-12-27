//! User settings: what the settings window edits and `settings.json` stores.
//!
//! Every struct has `#[serde(default)]`, so a file written by an older version (or edited by
//! hand) loads with defaults for whatever it lacks. `Settings::sanitized` repairs the rest.
//! `src/lib/ipc/settings.ts` mirrors these types for the frontend: change both together.

use serde::{Deserialize, Serialize};

use crate::hotkey::Chord;
use crate::models::{ProviderId, VoiceBackendId};

pub const SETTINGS_VERSION: u32 = 2;

pub const DEFAULT_TALK_HOTKEY: &str = "Ctrl+Alt+Space";
pub const DEFAULT_PANEL_HOTKEY: &str = "Ctrl+Alt+Shift+Space";
pub const DEFAULT_DAILY_SPEND_LIMIT_USD: f64 = 5.0;
/// A higher limit than this is meant as "no limit", which is stored as 0.
const HIGHEST_SPEND_LIMIT_USD: f64 = 10_000.0;

/// Longest monitor device name we keep (`\\.\DISPLAY12` is 13 characters).
const MAX_MONITOR_NAME: usize = 128;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: General,
    pub overlay: OverlayPrefs,
    pub hotkeys: Hotkeys,
    pub providers: ProviderPrefs,
    pub wake: WakePrefs,
    pub safety: SafetyPrefs,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: SETTINGS_VERSION,
            general: General::default(),
            overlay: OverlayPrefs::default(),
            hotkeys: Hotkeys::default(),
            providers: ProviderPrefs::default(),
            wake: WakePrefs::default(),
            safety: SafetyPrefs::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderPrefs {
    pub active_brain: ProviderId,
    pub active_voice: VoiceBackendId,
    pub gemini_model: String,
    pub gemini_live_model: String,
    pub openai_model: String,
    pub anthropic_model: String,
    pub google_search_enabled: bool,
    /// 0 switches the limit off.
    pub daily_spend_limit_usd: f64,
    pub voice_name: String,
}

impl Default for ProviderPrefs {
    fn default() -> Self {
        Self {
            active_brain: ProviderId::Gemini,
            active_voice: VoiceBackendId::GeminiLive,
            gemini_model: "gemini-helium".to_owned(),
            gemini_live_model: "gemini-live-1".to_owned(),
            openai_model: "gpt-6.1-terra".to_owned(),
            anthropic_model: "claude-sonnet-5-6".to_owned(),
            google_search_enabled: true,
            daily_spend_limit_usd: DEFAULT_DAILY_SPEND_LIMIT_USD,
            voice_name: "Aoede".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakePhrase {
    pub text: String,
    pub enabled: bool,
    /// Sensitivity in `0.1..=1.0` (higher = more sensitive).
    pub sensitivity: f32,
}

impl Default for WakePhrase {
    fn default() -> Self {
        Self {
            text: "Ultron".to_owned(),
            enabled: true,
            sensitivity: 0.65,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakePrefs {
    pub enabled: bool,
    pub phrases: Vec<WakePhrase>,
    pub mic_device: Option<String>,
}

impl Default for WakePrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            phrases: vec![
                WakePhrase {
                    text: "Ultron".to_owned(),
                    enabled: true,
                    sensitivity: 0.60,
                },
                WakePhrase {
                    text: "Hey Ultron".to_owned(),
                    enabled: true,
                    sensitivity: 0.68,
                },
                WakePhrase {
                    text: "Ultron uyan".to_owned(),
                    enabled: true,
                    sensitivity: 0.70,
                },
            ],
            mic_device: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyPrefs {
    pub confirm_t2_when_tainted: bool,
    /// Start with Windows, without showing anything.
    pub autostart: bool,
    pub external_mcp_servers: Vec<ExternalMcpServer>,
}

impl Default for SafetyPrefs {
    fn default() -> Self {
        Self {
            confirm_t2_when_tainted: true,
            autostart: true,
            external_mcp_servers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalMcpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub enabled: bool,
}

impl Default for ExternalMcpServer {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            args: Vec::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub language: Language,
}

/// The language the user picked for the interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Follow Windows: Turkish on a Turkish system, English everywhere else.
    #[default]
    System,
    Tr,
    En,
}

/// A language the interface actually exists in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    Tr,
    En,
}

impl UiLanguage {
    pub const fn as_str(self) -> &'static str {
        match self {
            UiLanguage::Tr => "tr",
            UiLanguage::En => "en",
        }
    }
}

impl Language {
    /// `system_locale` is a BCP 47 tag such as `tr-TR` or `en-US`.
    pub fn resolve(self, system_locale: &str) -> UiLanguage {
        match self {
            Language::Tr => UiLanguage::Tr,
            Language::En => UiLanguage::En,
            Language::System => {
                let primary = system_locale.split(['-', '_']).next().unwrap_or_default();
                if primary.eq_ignore_ascii_case("tr") {
                    UiLanguage::Tr
                } else {
                    UiLanguage::En
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayPrefs {
    /// Windows device name of the monitor the orb lives on (for example `\\.\DISPLAY2`).
    /// `None` follows the primary monitor. A name that is not connected falls back the same way.
    pub monitor: Option<String>,
    pub fullscreen: FullscreenBehavior,
    /// Calm animation: no fast motion, no flashes. The system-wide "show animations" switch
    /// has the same effect without touching this setting.
    pub reduce_motion: bool,
    /// When `false` (default), Ultron runs invisibly in the background on start-up and only shows
    /// the orb when summoned by wake word, hotkey, or tray icon, hiding again when dismissed.
    pub always_visible: bool,
}

/// What the overlay does while a full-screen app (a game, a video, a slide show) is in front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenBehavior {
    /// Step out of the way. The talk shortcut still brings the orb up for one conversation.
    #[default]
    Hide,
    /// Stay visible on top of the full-screen app.
    Show,
}

/// Global shortcuts in the grammar of [`crate::hotkey`]. An empty string turns one off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    /// Tap to start or end a conversation, hold to talk while it is held.
    pub talk: String,
    /// Opens and closes the panel.
    pub panel: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys {
            talk: DEFAULT_TALK_HOTKEY.to_owned(),
            panel: DEFAULT_PANEL_HOTKEY.to_owned(),
        }
    }
}

impl Settings {
    /// Repairs what a hand-edited or outdated file (or a buggy window) got wrong. Never fails:
    /// the app must start with whatever is on disk.
    pub fn sanitized(mut self) -> Self {
        if self.version < 2 {
            // Version 1 kept the orb on the screen; it now waits out of sight until it is called.
            self.overlay.always_visible = false;
            self.safety.autostart = true;
        }
        self.version = SETTINGS_VERSION;

        self.overlay.monitor = self
            .overlay
            .monitor
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty() && name.chars().count() <= MAX_MONITOR_NAME);

        self.hotkeys.talk = canonical_chord(&self.hotkeys.talk, DEFAULT_TALK_HOTKEY);
        self.hotkeys.panel = canonical_chord(&self.hotkeys.panel, DEFAULT_PANEL_HOTKEY);
        // One chord cannot mean two things; talking wins because it is the main action.
        if !self.hotkeys.talk.is_empty() && self.hotkeys.talk == self.hotkeys.panel {
            self.hotkeys.panel = String::new();
        }

        if !self.providers.daily_spend_limit_usd.is_finite()
            || self.providers.daily_spend_limit_usd < 0.0
        {
            self.providers.daily_spend_limit_usd = DEFAULT_DAILY_SPEND_LIMIT_USD;
        } else if self.providers.daily_spend_limit_usd > HIGHEST_SPEND_LIMIT_USD {
            self.providers.daily_spend_limit_usd = 0.0;
        }
        if self.providers.gemini_model.trim().is_empty() {
            self.providers.gemini_model = ProviderPrefs::default().gemini_model;
        }
        if self.providers.gemini_live_model.trim().is_empty() {
            self.providers.gemini_live_model = ProviderPrefs::default().gemini_live_model;
        }
        if self.providers.openai_model.trim().is_empty() {
            self.providers.openai_model = ProviderPrefs::default().openai_model;
        }
        if self.providers.anthropic_model.trim().is_empty() {
            self.providers.anthropic_model = ProviderPrefs::default().anthropic_model;
        }

        for phrase in &mut self.wake.phrases {
            phrase.text = phrase.text.trim().to_owned();
            if !phrase.sensitivity.is_finite() {
                phrase.sensitivity = 0.65;
            }
            phrase.sensitivity = phrase.sensitivity.clamp(0.1, 1.0);
        }
        self.wake.phrases.retain(|p| !p.text.is_empty());
        if self.wake.phrases.is_empty() {
            self.wake.phrases = WakePrefs::default().phrases;
        }
        self
    }
}

/// Canonical spelling of a valid chord, empty for "off", `fallback` for nonsense.
fn canonical_chord(text: &str, fallback: &str) -> String {
    match Chord::parse_setting(text) {
        Ok(Some(chord)) => chord.to_string(),
        Ok(None) => String::new(),
        Err(_) => fallback.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_file_moves_to_the_background_start() {
        let mut old = Settings {
            version: 1,
            ..Settings::default()
        };
        old.overlay.always_visible = true;
        old.safety.autostart = false;
        old.providers.daily_spend_limit_usd = 1e19;
        let now = old.sanitized();
        assert!(!now.overlay.always_visible);
        assert!(now.safety.autostart);
        assert_eq!(now.providers.daily_spend_limit_usd, 0.0);

        // What the user picks from now on stays.
        let mut picked = now;
        picked.overlay.always_visible = true;
        picked.safety.autostart = false;
        assert_eq!(picked.clone().sanitized(), picked);
    }

    #[test]
    fn defaults_are_already_sanitized() {
        let defaults = Settings::default();
        assert_eq!(defaults.clone().sanitized(), defaults);
        assert_eq!(defaults.hotkeys.talk, "Ctrl+Alt+Space");
        assert_eq!(defaults.overlay.fullscreen, FullscreenBehavior::Hide);
        assert_eq!(defaults.general.language, Language::System);
    }

    #[test]
    fn a_partial_file_gets_defaults_for_the_rest() {
        let settings: Settings = serde_json::from_str(
            r#"{ "general": { "language": "en" }, "overlay": { "monitor": "\\\\.\\DISPLAY2" } }"#,
        )
        .unwrap();
        assert_eq!(settings.general.language, Language::En);
        assert_eq!(settings.overlay.monitor.as_deref(), Some(r"\\.\DISPLAY2"));
        assert_eq!(settings.overlay.fullscreen, FullscreenBehavior::Hide);
        assert_eq!(settings.hotkeys, Hotkeys::default());
        assert_eq!(settings.version, SETTINGS_VERSION);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let settings: Settings = serde_json::from_str(
            r#"{ "future": { "x": 1 }, "hotkeys": { "talk": "Alt+F9", "extra": true } }"#,
        )
        .unwrap();
        assert_eq!(settings.hotkeys.talk, "Alt+F9");
    }

    #[test]
    fn serializes_with_snake_case_names() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(json["general"]["language"], "system");
        assert_eq!(json["overlay"]["fullscreen"], "hide");
        assert_eq!(json["overlay"]["monitor"], serde_json::Value::Null);
        assert_eq!(json["overlay"]["reduce_motion"], false);
        assert_eq!(json["hotkeys"]["panel"], "Ctrl+Alt+Shift+Space");
    }

    #[test]
    fn sanitizing_repairs_shortcuts() {
        let mut settings = Settings {
            version: 99,
            ..Settings::default()
        };
        settings.hotkeys.talk = "alt + ctrl + k".to_owned();
        settings.hotkeys.panel = "Banana".to_owned();
        let clean = settings.sanitized();
        assert_eq!(clean.version, SETTINGS_VERSION);
        assert_eq!(clean.hotkeys.talk, "Ctrl+Alt+K");
        assert_eq!(clean.hotkeys.panel, DEFAULT_PANEL_HOTKEY);
    }

    #[test]
    fn a_blank_shortcut_stays_off() {
        let mut settings = Settings::default();
        settings.hotkeys.panel = "  ".to_owned();
        assert_eq!(settings.sanitized().hotkeys.panel, "");
    }

    #[test]
    fn two_actions_cannot_share_a_shortcut() {
        let mut settings = Settings::default();
        settings.hotkeys.panel = "Space+Alt+Ctrl".to_owned();
        let clean = settings.sanitized();
        assert_eq!(clean.hotkeys.talk, "Ctrl+Alt+Space");
        assert_eq!(clean.hotkeys.panel, "");
    }

    #[test]
    fn sanitizing_cleans_the_monitor_name() {
        let mut settings = Settings::default();
        settings.overlay.monitor = Some("   ".to_owned());
        assert_eq!(settings.clone().sanitized().overlay.monitor, None);
        settings.overlay.monitor = Some(format!(" {} ", r"\\.\DISPLAY1"));
        assert_eq!(
            settings.clone().sanitized().overlay.monitor.as_deref(),
            Some(r"\\.\DISPLAY1")
        );
        settings.overlay.monitor = Some("x".repeat(500));
        assert_eq!(settings.sanitized().overlay.monitor, None);
    }

    #[test]
    fn system_language_follows_the_locale() {
        assert_eq!(Language::System.resolve("tr-TR"), UiLanguage::Tr);
        assert_eq!(Language::System.resolve("TR"), UiLanguage::Tr);
        assert_eq!(Language::System.resolve("tr_TR"), UiLanguage::Tr);
        assert_eq!(Language::System.resolve("en-US"), UiLanguage::En);
        assert_eq!(Language::System.resolve("de-DE"), UiLanguage::En);
        assert_eq!(Language::System.resolve(""), UiLanguage::En);
        assert_eq!(Language::En.resolve("tr-TR"), UiLanguage::En);
        assert_eq!(Language::Tr.resolve("en-US"), UiLanguage::Tr);
        assert_eq!(UiLanguage::Tr.as_str(), "tr");
    }
}
