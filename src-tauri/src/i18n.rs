//! Every text the Rust side shows to the user: the tray, the message boxes, the window titles
//! and the sample lines of the settings preview. (The windows keep their own texts in the
//! frontend.)
//!
//! There is one exhaustive `match` per language, so a key without a translation does not
//! compile. `{app}` stands for the product name, which is spelled out in one place only.
//! Turkish comes first and speaks to the user informally ("sen"); a Turkish sentence never
//! hangs a suffix on `{app}`, because the suffix would depend on the name.

use ultron_core::app::APP_NAME;
use ultron_core::settings::UiLanguage;

/// A text the Rust side can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    /// Message box: the WebView2 runtime is missing.
    WebviewMissing,
    /// Message box: start-up failed. The technical reason follows it on lines of its own.
    StartupFailed,
    /// Tray menu: shows the panel.
    TrayOpenPanel,
    /// Tray menu: hides the panel.
    TrayClosePanel,
    /// Tray menu, check item: ticked while the microphone is switched off.
    TrayMicrophoneOff,
    TraySettings,
    TrayQuit,
    /// Tray tooltip while the microphone is switched off. (Otherwise it is the product name.)
    TooltipMicrophoneOff,
    PanelTitle,
    SettingsTitle,
    /// Settings preview of the listening state: something the user might say.
    PreviewUserLine,
    /// Settings preview of the speaking state: something the assistant might answer.
    PreviewAssistantLine,
    /// The user stopped everything.
    Stopped,
    /// First words after a start by hand.
    GreetingWake,
    /// The same without a wake word.
    GreetingHotkey,
    /// A reminder is due.
    Reminder,
    /// The daily limit from the settings is reached.
    SpendLimit,
    NotConnected,
    /// The agent used all its steps.
    TooManySteps,
    /// The agent repeats itself.
    GoingInCircles,
    /// The model declined to answer.
    Refused,
    ErrorOffline,
    ErrorLimit,
    ErrorSignIn,
    /// A technical reason may follow in brackets.
    ErrorProvider,
    VoiceFailed,
    VoiceLimit,
    VoiceMicrophone,
    /// The conversation goes on with the local voice.
    VoiceLimitLocal,
    VoiceFailedLocal,
    KeyRefused,
    KeyUnchecked,
    /// Shown in the browser after signing in.
    BrowserDone,
    AntigravityMissing,
    AntigravitySignedOut,
    ClaudeCodeMissing,
}

/// The text for `key` in `language`, with the product name filled in.
pub fn text(language: UiLanguage, key: Text) -> String {
    let template = match language {
        UiLanguage::Tr => turkish(key),
        UiLanguage::En => english(key),
    };
    template.replace("{app}", APP_NAME)
}

fn turkish(key: Text) -> &'static str {
    match key {
        Text::WebviewMissing => {
            "{app}, Microsoft Edge WebView2 Runtime olmadan çalışamaz.\n\n\
             WebView2 Runtime'ı kur, sonra uygulamayı yeniden başlat."
        }
        Text::StartupFailed => "{app} başlatılamadı.",
        Text::TrayOpenPanel => "Paneli aç",
        Text::TrayClosePanel => "Paneli kapat",
        Text::TrayMicrophoneOff => "Mikrofon kapalı",
        Text::TraySettings => "Ayarlar…",
        Text::TrayQuit => "Çıkış",
        Text::TooltipMicrophoneOff => "{app} (mikrofon kapalı)",
        Text::PanelTitle => "{app}",
        Text::SettingsTitle => "{app} Ayarları",
        Text::PreviewUserLine => "Yarın hava nasıl olacak?",
        Text::PreviewAssistantLine => "Yarın parçalı bulutlu, en yüksek 18 derece.",
        Text::Stopped => "Durdurdum.",
        Text::GreetingWake => "Hazırım. “{phrase}” de, buradayım.",
        Text::GreetingHotkey => "Hazırım. {chord} ile beni çağırabilirsin.",
        Text::Reminder => "Hatırlatma: {text}",
        Text::SpendLimit => {
            "Bugünkü {limit} $ harcama sınırına ulaşıldı. Sınırı Ayarlar’dan değiştirebilirsin."
        }
        Text::NotConnected => "Henüz bağlı bir yapay zekâ hesabı yok. Ayarlar’dan bir hesap bağla.",
        Text::TooManySteps => {
            "Bu iş beklediğimden uzun sürdü, burada duruyorum. Devam etmemi istersen söyle."
        }
        Text::GoingInCircles => "Aynı şeyi deneyip duruyorum, sonuç değişmiyor. Burada bıraktım.",
        Text::Refused => "Buna yardımcı olamıyorum.",
        Text::ErrorOffline => "Sağlayıcıya ulaşamadım. İnternet bağlantını kontrol eder misin?",
        Text::ErrorLimit => {
            "Hesabının kullanım sınırına ulaşıldı. Biraz sonra tekrar dene ya da başka bir hesap bağla."
        }
        Text::ErrorSignIn => {
            "Hesap girişi kabul edilmedi. Ayarlar → Hesaplar bölümünden yeniden bağlan."
        }
        Text::ErrorProvider => "Sağlayıcı bu isteği yanıtlayamadı.",
        Text::VoiceFailed => "Ses bağlantısı kurulamadı.",
        Text::VoiceLimit => "Canlı ses kotası doldu.",
        Text::VoiceMicrophone => {
            "Mikrofona ulaşamıyorum. Windows’un mikrofon iznini ve cihazı kontrol et."
        }
        Text::VoiceLimitLocal => {
            "Canlı ses kotası doldu, yerel sesle devam ediyorum. Seni dinliyorum."
        }
        Text::VoiceFailedLocal => {
            "Canlı sese bağlanamadım, yerel sesle devam ediyorum. Seni dinliyorum."
        }
        Text::KeyRefused => "Sağlayıcı bu anahtarı kabul etmedi.",
        Text::KeyUnchecked => "Anahtar kaydedildi ama şu an doğrulanamadı.",
        Text::BrowserDone => "Giriş tamamlandı. Bu sekmeyi kapatıp uygulamaya dönebilirsin.",
        Text::AntigravityMissing => "Antigravity (agy) bu bilgisayarda kurulu değil.",
        Text::AntigravitySignedOut => "Google hesabınla giriş yapman gerekiyor.",
        Text::ClaudeCodeMissing => "Claude Code bu bilgisayarda kurulu değil.",
    }
}

fn english(key: Text) -> &'static str {
    match key {
        Text::WebviewMissing => {
            "{app} cannot run without the Microsoft Edge WebView2 Runtime.\n\n\
             Install the WebView2 Runtime, then start the app again."
        }
        Text::StartupFailed => "{app} could not start.",
        Text::TrayOpenPanel => "Open panel",
        Text::TrayClosePanel => "Close panel",
        Text::TrayMicrophoneOff => "Microphone off",
        Text::TraySettings => "Settings…",
        Text::TrayQuit => "Quit",
        Text::TooltipMicrophoneOff => "{app} (microphone off)",
        Text::PanelTitle => "{app}",
        Text::SettingsTitle => "{app} Settings",
        Text::PreviewUserLine => "What will the weather be like tomorrow?",
        Text::PreviewAssistantLine => "Partly cloudy tomorrow, with a high of 18 degrees.",
        Text::Stopped => "Stopped.",
        Text::GreetingWake => "Ready. Say “{phrase}” and I am here.",
        Text::GreetingHotkey => "Ready. Call me with {chord}.",
        Text::Reminder => "Reminder: {text}",
        Text::SpendLimit => {
            "Today’s spending limit of ${limit} is reached. You can change it in the settings."
        }
        Text::NotConnected => "No AI account is connected yet. Connect one in the settings.",
        Text::TooManySteps => {
            "This took more steps than I may use, so I stop here. Tell me if I should go on."
        }
        Text::GoingInCircles => "I keep trying the same thing without a result, so I stopped.",
        Text::Refused => "I cannot help with that.",
        Text::ErrorOffline => {
            "I could not reach the provider. Please check your internet connection."
        }
        Text::ErrorLimit => {
            "Your account reached its usage limit. Try again later or connect another account."
        }
        Text::ErrorSignIn => {
            "The account was not accepted. Connect it again under Settings → Accounts."
        }
        Text::ErrorProvider => "The provider could not answer this request.",
        Text::VoiceFailed => "The voice connection could not be made.",
        Text::VoiceLimit => "The live voice quota is used up.",
        Text::VoiceMicrophone => {
            "I cannot use the microphone. Check the device and its permission in Windows."
        }
        Text::VoiceLimitLocal => {
            "The live voice quota is used up. I go on with the local voice and I am listening."
        }
        Text::VoiceFailedLocal => {
            "Live voice is not reachable. I go on with the local voice and I am listening."
        }
        Text::KeyRefused => "The provider did not accept this key.",
        Text::KeyUnchecked => "The key is saved but could not be checked right now.",
        Text::BrowserDone => "You are signed in. You can close this tab and go back to the app.",
        Text::AntigravityMissing => "Antigravity (agy) is not installed on this PC.",
        Text::AntigravitySignedOut => "You have to sign in with your Google account.",
        Text::ClaudeCodeMissing => "Claude Code is not installed on this PC.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Text; 36] = [
        Text::WebviewMissing,
        Text::StartupFailed,
        Text::TrayOpenPanel,
        Text::TrayClosePanel,
        Text::TrayMicrophoneOff,
        Text::TraySettings,
        Text::TrayQuit,
        Text::TooltipMicrophoneOff,
        Text::PanelTitle,
        Text::SettingsTitle,
        Text::PreviewUserLine,
        Text::PreviewAssistantLine,
        Text::Stopped,
        Text::GreetingWake,
        Text::GreetingHotkey,
        Text::Reminder,
        Text::SpendLimit,
        Text::NotConnected,
        Text::TooManySteps,
        Text::GoingInCircles,
        Text::Refused,
        Text::ErrorOffline,
        Text::ErrorLimit,
        Text::ErrorSignIn,
        Text::ErrorProvider,
        Text::VoiceFailed,
        Text::VoiceLimit,
        Text::VoiceMicrophone,
        Text::VoiceLimitLocal,
        Text::VoiceFailedLocal,
        Text::KeyRefused,
        Text::KeyUnchecked,
        Text::BrowserDone,
        Text::AntigravityMissing,
        Text::AntigravitySignedOut,
        Text::ClaudeCodeMissing,
    ];

    const TRAY_MENU: [Text; 5] = [
        Text::TrayOpenPanel,
        Text::TrayClosePanel,
        Text::TrayMicrophoneOff,
        Text::TraySettings,
        Text::TrayQuit,
    ];

    /// The caller puts these in.
    const FILLED_IN_LATER: [&str; 4] = ["{phrase}", "{chord}", "{text}", "{limit}"];

    const LANGUAGES: [UiLanguage; 2] = [UiLanguage::Tr, UiLanguage::En];

    #[test]
    fn every_text_exists_in_every_language() {
        for language in LANGUAGES {
            for key in ALL {
                let text = text(language, key);
                assert!(!text.trim().is_empty(), "{language:?} {key:?}");
                let left = FILLED_IN_LATER
                    .iter()
                    .fold(text.clone(), |text, name| text.replace(name, ""));
                assert!(
                    !left.contains(['{', '}']),
                    "{language:?} {key:?}: a placeholder was left in `{text}`"
                );
            }
        }
    }

    #[test]
    fn the_product_name_is_never_spelled_out_in_a_template() {
        for key in ALL {
            for template in [turkish(key), english(key)] {
                assert!(
                    !template.contains(APP_NAME),
                    "{key:?}: write {{app}} instead of the name in `{template}`"
                );
            }
        }
        assert!(text(UiLanguage::Tr, Text::StartupFailed).starts_with(APP_NAME));
        assert!(text(UiLanguage::En, Text::SettingsTitle).starts_with(APP_NAME));
    }

    #[test]
    fn turkish_never_hangs_a_suffix_on_the_product_name() {
        for key in ALL {
            assert!(
                !turkish(key).contains("{app}'"),
                "{key:?}: the suffix would be wrong after a rename"
            );
        }
    }

    #[test]
    fn menu_texts_contain_no_mnemonic_marker() {
        // Windows menus read `&` as "underline the next letter".
        for language in LANGUAGES {
            for key in TRAY_MENU {
                assert!(!text(language, key).contains('&'), "{language:?} {key:?}");
            }
        }
    }

    #[test]
    fn the_languages_differ_where_they_should() {
        for key in ALL {
            if key == Text::PanelTitle {
                continue; // Just the product name in both.
            }
            assert_ne!(turkish(key), english(key), "{key:?} is not translated");
        }
    }
}
