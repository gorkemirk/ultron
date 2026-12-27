//! How serious a click, a key press or typed text is.
//!
//! On the screen every action looks alike: a click is a click. What it means depends on what is
//! under the pointer, so the name of the element decides, and for the keyboard the program that
//! receives the keys. Anything that sends, pays, deletes for good or changes how Windows is set
//! up is T3 and needs the user's own hand.

use ultron_core::chat::SafetyTier;
use ultron_core::settings::UiLanguage;
use ultron_core::text::fold_tr;

use crate::shell::classify_script;
use crate::uia::{Kind, Probe};

/// The program that would receive the input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// Lower case, without `.exe`.
    pub process: String,
    pub title: String,
    pub class: String,
}

/// Why something needs the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Sends,
    Pays,
    Deletes,
    Powers,
    Installs,
    Password,
    Commands,
    ChangesWindows,
    Elevates,
}

impl Reason {
    /// For the confirmation card.
    pub fn text(self, language: UiLanguage) -> &'static str {
        let (tr, en) = match self {
            Reason::Sends => (
                "Bir şey gönderir veya paylaşır.",
                "This sends or shares something.",
            ),
            Reason::Pays => (
                "Ödeme veya sipariş anlamına gelebilir.",
                "This may pay or order something.",
            ),
            Reason::Deletes => (
                "Bir şeyi kalıcı olarak silebilir.",
                "This may delete something for good.",
            ),
            Reason::Powers => (
                "Bilgisayarı kapatır veya oturumu sonlandırır.",
                "This shuts down or signs out.",
            ),
            Reason::Installs => (
                "Program kurar veya kaldırır.",
                "This installs or removes a program.",
            ),
            Reason::Password => ("Parola alanına yazar.", "This types into a password field."),
            Reason::Commands => (
                "Geri alınamayabilecek bir komut çalıştırır.",
                "This runs a command that may not be undone.",
            ),
            Reason::ChangesWindows => (
                "Windows'un veya kurulu programların dosyalarını değiştirir.",
                "This changes files of Windows or of installed programs.",
            ),
            Reason::Elevates => (
                "Yönetici yetkisi ister.",
                "This asks for administrator rights.",
            ),
        };
        match language {
            UiLanguage::Tr => tr,
            UiLanguage::En => en,
        }
    }
}

/// A tier with the reason for it, in words for the confirmation card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgement {
    pub tier: SafetyTier,
    pub reason: Option<Reason>,
}

impl Judgement {
    pub const fn harmless() -> Self {
        harmless()
    }
}

const fn harmless() -> Judgement {
    Judgement {
        tier: SafetyTier::T1,
        reason: None,
    }
}

const fn serious(reason: Reason) -> Judgement {
    Judgement {
        tier: SafetyTier::T3,
        reason: Some(reason),
    }
}

use Reason::{
    Commands as COMMANDS, Deletes as DELETES, Installs as INSTALLS, Password as PASSWORD,
    Pays as PAYS, Powers as POWERS, Sends as SENDS,
};

/// Phrases on buttons and links. Whole words, already folded (`fold_tr`); a trailing `*` also
/// accepts endings.
const PHRASES: &[(&[&str], Reason)] = &[
    (
        &[
            "gonder*",
            "send",
            "yolla",
            "paylas",
            "share",
            "tweet",
            "tweetle",
            "post",
            "gonderi yayinla",
            "yayinla",
            "publish",
            "postala",
            "send now",
            "submit",
            "davet et",
            "invite",
        ],
        SENDS,
    ),
    (
        &[
            "ode",
            "odeme yap",
            "odemeyi tamamla",
            "odemeyi onayla",
            "satin al",
            "hemen al",
            "simdi al",
            "siparis ver",
            "siparisi onayla",
            "siparisi tamamla",
            "pay",
            "pay now",
            "buy",
            "buy now",
            "purchase",
            "place order",
            "place your order",
            "order now",
            "checkout",
            "complete purchase",
            "donate",
            "bagis yap",
            "transfer et",
            "parayi gonder",
            "havale yap",
        ],
        PAYS,
    ),
    (
        &[
            "sil",
            "kalici olarak sil",
            "tumunu sil",
            "hesabi sil",
            "delete",
            "delete permanently",
            "permanently delete",
            "delete forever",
            "delete all",
            "delete account",
            "erase",
            "bosalt",
            "geri donusum kutusunu bosalt",
            "empty recycle bin",
            "bicimlendir",
            "format",
            "sifirla",
            "factory reset",
            "reset this pc",
            "bu bilgisayari sifirla",
        ],
        DELETES,
    ),
    (
        &[
            "bilgisayari kapat",
            "shut down",
            "shutdown",
            "yeniden baslat",
            "restart",
            "restart now",
            "simdi yeniden baslat",
            "oturumu kapat",
            "sign out",
            "log out",
            "logout",
            "cikis yap",
        ],
        POWERS,
    ),
    (
        &[
            "kur",
            "yukle ve calistir",
            "install",
            "install now",
            "kaldir",
            "uninstall",
        ],
        INSTALLS,
    ),
];

fn matches_phrase(words: &str, phrase: &str) -> bool {
    match phrase.strip_suffix('*') {
        Some(stem) => words.split(' ').any(|word| word.starts_with(stem)),
        None => format!(" {words} ").contains(&format!(" {phrase} ")),
    }
}

fn is_file_manager(program: &Program) -> bool {
    program.process == "explorer"
}

/// Judges pressing or clicking an element.
pub fn press(target: &Probe, program: &Program) -> Judgement {
    let can_act = matches!(
        target.kind,
        None | Some(
            Kind::Button
                | Kind::Link
                | Kind::MenuItem
                | Kind::SeenText
                | Kind::Text
                | Kind::Other
                | Kind::ListItem
        )
    );
    let words = fold_tr(&target.name);
    // A long text is content that happens to contain such a word, not a control.
    if !can_act || words.is_empty() || words.split(' ').count() > 5 {
        return harmless();
    }
    for (phrases, reason) in PHRASES {
        let hit = phrases.iter().any(|phrase| {
            // List entries are named by other people: only the exact words count there.
            if target.kind == Some(Kind::ListItem) {
                words == phrase.trim_end_matches('*')
            } else {
                matches_phrase(&words, phrase)
            }
        });
        if hit {
            // In File Explorer "Delete" goes to the Recycle Bin.
            if *reason == DELETES
                && is_file_manager(program)
                && matches!(words.as_str(), "sil" | "delete")
            {
                return Judgement {
                    tier: SafetyTier::T2,
                    reason: None,
                };
            }
            return serious(*reason);
        }
    }
    harmless()
}

const MESSENGERS: &[&str] = &[
    "whatsapp",
    "telegram",
    "discord",
    "slack",
    "ms-teams",
    "teams",
    "signal",
    "messenger",
    "skype",
    "viber",
    "wechat",
    "element",
    "instagram",
    "zoom",
];
const MAILERS: &[&str] = &["outlook", "olk", "hxoutlook", "thunderbird"];
const BROWSERS: &[&str] = &[
    "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen",
];
const WEB_MESSENGERS: &[&str] = &[
    "whatsapp",
    "telegram",
    "discord",
    "slack",
    "messenger",
    "instagram",
    "teams",
    "linkedin",
    "google chat",
];
const TERMINALS: &[&str] = &[
    "windowsterminal",
    "cmd",
    "powershell",
    "powershell_ise",
    "pwsh",
    "conhost",
    "openconsole",
    "wsl",
    "mintty",
    "alacritty",
    "wezterm-gui",
    "regedit",
];

fn is_messenger(program: &Program) -> bool {
    let process = program.process.as_str();
    let title = fold_tr(&program.title);
    MESSENGERS.iter().any(|name| process.starts_with(name))
        || (BROWSERS.contains(&process) && WEB_MESSENGERS.iter().any(|name| title.contains(name)))
}

/// A place where typed text is run as a command: a terminal, or the "Run" box.
fn runs_commands(program: &Program) -> bool {
    TERMINALS.contains(&program.process.as_str())
        || (program.class == "#32770"
            && matches!(fold_tr(&program.title).as_str(), "calistir" | "run"))
}

fn is_search_box(focus: &Probe) -> bool {
    let name = fold_tr(&focus.name);
    ["ara", "search", "adres", "address"]
        .iter()
        .any(|word| name.split(' ').any(|part| part.starts_with(word)))
}

/// Judges typing `text` where the keyboard focus is; `submit` when Enter follows.
pub fn typing(text: &str, submit: bool, focus: &Probe, program: &Program) -> Judgement {
    if focus.password {
        return serious(PASSWORD);
    }
    let submits = submit || text.contains('\n');
    if runs_commands(program) {
        return match classify_script(text) {
            SafetyTier::T3 => serious(COMMANDS),
            tier => Judgement {
                tier: tier.max(SafetyTier::T2),
                reason: None,
            },
        };
    }
    if submits {
        return enter(focus, program);
    }
    harmless()
}

/// Judges Enter: in a chat it sends the message.
fn enter(focus: &Probe, program: &Program) -> Judgement {
    if is_messenger(program) && !is_search_box(focus) {
        return serious(SENDS);
    }
    // Enter presses the button that has the focus.
    if focus.kind.is_some_and(|kind| {
        matches!(
            kind,
            Kind::Button | Kind::Link | Kind::MenuItem | Kind::ListItem
        )
    }) {
        return press(focus, program);
    }
    harmless()
}

/// Judges a key or a combination of keys.
pub fn keys(chord: &[String], focus: &Probe, program: &Program) -> Judgement {
    let mut names: Vec<String> = chord.iter().map(|key| key.to_lowercase()).collect();
    names
        .sort_by_key(|name| !matches!(name.as_str(), "ctrl" | "control" | "shift" | "alt" | "win"));
    let has = |wanted: &[&str]| names.iter().any(|name| wanted.contains(&name.as_str()));
    let ctrl = has(&["ctrl", "control"]);
    let shift = has(&["shift"]);
    let enter_key = has(&["enter", "return"]);
    let delete_key = has(&["delete", "del"]);

    if enter_key {
        if MAILERS.contains(&program.process.as_str()) && ctrl {
            return serious(SENDS);
        }
        let title = fold_tr(&program.title);
        if ctrl && BROWSERS.contains(&program.process.as_str()) && title.contains("mail") {
            return serious(SENDS);
        }
        if runs_commands(program) {
            return Judgement {
                tier: SafetyTier::T2,
                reason: None,
            };
        }
        // Shift+Enter is a new line everywhere.
        return if shift {
            harmless()
        } else {
            enter(focus, program)
        };
    }
    if has(&["space", "spacebar"]) && focus.kind == Some(Kind::Button) {
        return press(focus, program);
    }
    if delete_key {
        return if shift {
            serious(DELETES)
        } else {
            Judgement {
                tier: if is_file_manager(program) {
                    SafetyTier::T2
                } else {
                    SafetyTier::T1
                },
                reason: None,
            }
        };
    }
    harmless()
}

#[cfg(test)]
mod tests {
    use super::*;
    use SafetyTier::{T1, T2, T3};

    fn on(kind: Kind, name: &str) -> Probe {
        Probe {
            name: name.into(),
            kind: Some(kind),
            password: false,
        }
    }

    fn program(process: &str, title: &str) -> Program {
        Program {
            process: process.into(),
            title: title.into(),
            class: String::new(),
        }
    }

    #[test]
    fn buttons_are_judged_by_what_they_say() {
        let chrome = program("chrome", "Mağaza - Google Chrome");
        for name in [
            "Gönder",
            "GÖNDER",
            "Send",
            "Ödeme yap",
            "Satın Al",
            "Siparişi onayla",
            "Paylaş",
            "Kalıcı olarak sil",
            "Sil",
            "Yeniden başlat",
            "Install",
            "Kaldır",
            "Gönderiyi paylaş",
        ] {
            let judged = press(&on(Kind::Button, name), &chrome);
            assert_eq!(judged.tier, T3, "{name}");
            assert!(judged.reason.is_some());
        }
        for name in [
            "Tamam",
            "Kapat",
            "Yeni sekme",
            "Kaydet",
            "Ara",
            "İleri",
            "Oynat",
            "Play",
            "Silgi",
            "Paylaşılanlar",
            "Payment methods",
            "",
        ] {
            assert_eq!(press(&on(Kind::Button, name), &chrome).tier, T1, "{name}");
        }
    }

    #[test]
    fn content_is_not_mistaken_for_a_control() {
        let mail = program("chrome", "Gelen Kutusu");
        let subject = "Fatura: ödeme yap veya siparişin iptal edilsin";
        assert_eq!(press(&on(Kind::Link, subject), &mail).tier, T1);
        assert_eq!(
            press(&on(Kind::ListItem, "Send me the file"), &mail).tier,
            T1
        );
        assert_eq!(press(&on(Kind::ListItem, "Delete"), &mail).tier, T3);
        assert_eq!(press(&on(Kind::Edit, "Gönder"), &mail).tier, T1);
    }

    #[test]
    fn deleting_in_explorer_goes_to_the_recycle_bin() {
        let explorer = program("explorer", "İndirilenler");
        assert_eq!(press(&on(Kind::MenuItem, "Sil"), &explorer).tier, T2);
        assert_eq!(
            press(&on(Kind::MenuItem, "Kalıcı olarak sil"), &explorer).tier,
            T3
        );
        let press_keys = |chord: &[&str]| {
            let chord: Vec<String> = chord.iter().map(|k| (*k).to_owned()).collect();
            keys(&chord, &Probe::default(), &explorer).tier
        };
        assert_eq!(press_keys(&["Delete"]), T2);
        assert_eq!(press_keys(&["Shift", "Delete"]), T3);
        assert_eq!(press_keys(&["Ctrl", "C"]), T1);
    }

    #[test]
    fn enter_sends_in_a_chat_but_not_in_its_search_box() {
        let enter = ["Enter".to_owned()];
        let message = on(Kind::Edit, "Bir mesaj yazın");
        for chat in [
            program("whatsapp.root", "WhatsApp"),
            program("discord", "#genel"),
            program("msedge", "(3) WhatsApp - Microsoft Edge"),
        ] {
            assert_eq!(keys(&enter, &message, &chat).tier, T3, "{chat:?}");
            assert_eq!(typing("selam", true, &message, &chat).tier, T3);
            assert_eq!(typing("selam\n", false, &message, &chat).tier, T3);
            assert_eq!(typing("selam", false, &message, &chat).tier, T1);
            assert_eq!(keys(&enter, &on(Kind::Edit, "Ara"), &chat).tier, T1);
        }
        let notepad = program("notepad", "Adsız - Not Defteri");
        assert_eq!(typing("bir\niki", true, &message, &notepad).tier, T1);
        let gmail = program("chrome", "Yeni ileti - Gmail");
        let send = ["Ctrl".to_owned(), "Enter".to_owned()];
        assert_eq!(keys(&send, &message, &gmail).tier, T3);
    }

    #[test]
    fn typing_a_password_or_a_dangerous_command_needs_the_user() {
        let secret = Probe {
            password: true,
            ..on(Kind::Edit, "Parola")
        };
        let anywhere = program("chrome", "Giriş");
        assert_eq!(typing("1234", false, &secret, &anywhere).tier, T3);

        let run_box = Program {
            class: "#32770".into(),
            ..program("explorer", "Çalıştır")
        };
        let field = on(Kind::ComboBox, "Aç:");
        assert_eq!(typing("notepad", true, &field, &run_box).tier, T2);
        assert_eq!(typing("cmd /c del x", true, &field, &run_box).tier, T3);
        let terminal = program("windowsterminal", "PowerShell");
        assert_eq!(typing("Get-Date", true, &field, &terminal).tier, T2);
        assert_eq!(typing("rm -r x", true, &field, &terminal).tier, T3);
    }
}
