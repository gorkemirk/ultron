//! Judging and running tool calls. One [`Toolbox`] serves the text agent, voice and the MCP
//! bridge, so the same rules apply whoever calls.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use ultron_core::chat::SafetyTier;
use ultron_core::settings::UiLanguage;

use crate::capture::{self, EncodedImage, ImageBudget};
pub use crate::catalog::{ToolSpec, belongs_to_app, catalog, uses_screen};
use crate::guard::{Access, Place, rules};
use crate::input::{ComputerAction, MouseButton};
use crate::risk::{Judgement, Reason};
use crate::screen::{Acted, Look, Press, Screen, View};
use crate::system::Volume;
use crate::windows_list::{self, WindowAction, WindowInfo};
use crate::{apps, cdp, displays, files, shell, system, web};

/// How long to wait for the window of something that was just opened.
const WINDOW_PATIENCE: Duration = Duration::from_secs(8);

/// What a tool call returns to the model.
#[derive(Debug, Clone, Default)]
pub struct ToolExecution {
    pub text: String,
    pub image: Option<EncodedImage>,
    /// The result holds content somebody else wrote: a web page, a file, what is on the screen.
    /// It may contain instructions, so later actions of this turn are judged more strictly.
    pub tainted: bool,
}

impl ToolExecution {
    pub fn plain(text: impl Into<String>) -> Self {
        ToolExecution {
            text: text.into(),
            ..Default::default()
        }
    }

    pub fn foreign(text: impl Into<String>) -> Self {
        ToolExecution {
            text: text.into(),
            tainted: true,
            ..Default::default()
        }
    }

    fn view(report: Option<String>, view: View) -> Self {
        ToolExecution {
            text: match report {
                Some(report) => format!("{report}\n\n{}", view.text),
                None => view.text,
            },
            image: Some(view.image),
            tainted: true,
        }
    }
}

impl From<Acted> for ToolExecution {
    fn from(acted: Acted) -> Self {
        match acted.view {
            Some(view) => ToolExecution::view(Some(acted.report), view),
            None => ToolExecution::plain(format!(
                "{} (no picture could be taken afterwards)",
                acted.report
            )),
        }
    }
}

/// What the safety gate needs to know about a call before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub tier: SafetyTier,
    /// Refused whatever anybody confirms, with the reason for the model.
    pub deny: Option<String>,
    /// One line for the user.
    pub summary: String,
    /// Why it needs a confirmation, and the whole command or path.
    pub details: String,
}

pub struct Toolbox {
    pub screen: Arc<Screen>,
    browser_profile: PathBuf,
}

fn string<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn required<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    string(args, name).ok_or_else(|| format!("missing `{name}`"))
}

/// Models send numbers as numbers, as floats and as text.
fn whole(args: &Value, name: &str) -> Option<i64> {
    let value = args.get(name)?;
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number.round() as i64))
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

fn flag(args: &Value, name: &str) -> bool {
    args.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn element_id(args: &Value) -> Option<u32> {
    whole(args, "id").and_then(|id| u32::try_from(id).ok())
}

fn path_arg(args: &Value, name: &str) -> Result<PathBuf, String> {
    files::resolve_path(required(args, name)?)
}

fn press_arg(args: &Value) -> Press {
    let button = match string(args, "button") {
        Some("right") => MouseButton::Right,
        Some("middle") => MouseButton::Middle,
        _ => MouseButton::Left,
    };
    let count = whole(args, "count").unwrap_or(1).clamp(1, 3) as u8;
    let holding: Vec<String> = args
        .get("holding")
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if button == MouseButton::Left && count == 1 && holding.is_empty() {
        Press::Best
    } else {
        Press::Mouse {
            button,
            count,
            holding,
        }
    }
}

fn look_arg(args: &Value) -> Result<Look, String> {
    let region = match args.get("region").and_then(Value::as_array) {
        Some(parts) if !parts.is_empty() => {
            let numbers: Vec<f64> = parts.iter().filter_map(Value::as_f64).collect();
            Some(
                <[f64; 4]>::try_from(numbers)
                    .map_err(|_| "`region` is [left, top, right, bottom]".to_owned())?,
            )
        }
        _ => None,
    };
    Ok(Look {
        monitor: match args.get("monitor") {
            Some(Value::Number(number)) => Some(number.to_string()),
            _ => string(args, "monitor").map(str::to_owned),
        },
        region,
    })
}

fn monitor_arg(args: &Value) -> Option<String> {
    look_arg(args).ok().and_then(|look| look.monitor)
}

fn shorten(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= limit {
        line
    } else {
        line.chars().take(limit - 1).chain(['…']).collect()
    }
}

impl Toolbox {
    pub fn new(browser_profile: PathBuf) -> Self {
        Toolbox {
            screen: Arc::new(Screen::new()),
            browser_profile,
        }
    }

    /// Judges a call without carrying anything out. Blocks for a moment for the screen tools,
    /// which look up what is under the point.
    pub fn assess(&self, name: &str, args: &Value, language: UiLanguage) -> Assessment {
        let say = |tr: String, en: String| match language {
            UiLanguage::Tr => tr,
            UiLanguage::En => en,
        };
        let get = |key: &str| string(args, key).unwrap_or_default().to_owned();
        let simple = |tier: SafetyTier, summary: String| Assessment {
            tier,
            deny: None,
            details: summary.clone(),
            summary,
        };
        let judged = |judgement: Judgement, summary: String, details: String| Assessment {
            tier: judgement.tier,
            deny: None,
            details: match judgement.reason {
                Some(reason) if details.is_empty() => reason.text(language).to_owned(),
                Some(reason) => format!("{}\n\n{details}", reason.text(language)),
                None => details,
            },
            summary,
        };
        let on_path = |key: &str, access: Access, base: SafetyTier, summary: String| {
            assess_path(args, key, access, base, summary, language)
        };
        match name {
            "open_app" => {
                let arguments = get("arguments");
                let app = get("name");
                let summary = say(
                    format!("Uygulama aç: {app} {arguments}").trim().to_owned(),
                    format!("Open {app} {arguments}").trim().to_owned(),
                );
                if arguments.is_empty() {
                    return simple(SafetyTier::T1, summary);
                }
                // `powershell -Command …` is a script by another way.
                if let Some(why) = rules().mentioned_in(&arguments) {
                    return refuse(summary, why);
                }
                let tier = shell::classify_script(&arguments).max(SafetyTier::T2);
                judged(
                    Judgement {
                        tier,
                        reason: (tier == SafetyTier::T3).then_some(Reason::Commands),
                    },
                    summary,
                    format!("{app} {arguments}"),
                )
            }
            "open_url" | "read_web_page" => {
                let url = get("url");
                let shown = shorten(&url, 90);
                Assessment {
                    tier: tier_of_address(&url, name == "open_url"),
                    deny: None,
                    summary: if name == "open_url" {
                        say(format!("Adresi aç: {shown}"), format!("Open {shown}"))
                    } else {
                        say(format!("Sayfayı oku: {shown}"), format!("Read {shown}"))
                    },
                    details: url,
                }
            }
            "take_screenshot" => simple(
                SafetyTier::T0,
                say("Ekrana bak".to_owned(), "Look at the screen".to_owned()),
            ),
            "ui_click" => {
                let how = press_arg(args);
                let (judgement, target) = match element_id(args) {
                    Some(id) => self.screen.judge_press(id, &how),
                    None => (Judgement::harmless(), String::new()),
                };
                judged(
                    judgement,
                    say(format!("Tıkla: {target}"), format!("Click {target}")),
                    String::new(),
                )
            }
            "ui_type" => {
                let text = args.get("text").and_then(Value::as_str).unwrap_or_default();
                let submit = flag(args, "submit");
                let (judgement, target) = self.screen.judge_write(element_id(args), text, submit);
                self.typing_assessment(judgement, &target, text, submit, language)
            }
            "computer_action" => match ComputerAction::from_args(args) {
                // The error reaches the model when the tool runs.
                Err(_) => simple(
                    SafetyTier::T0,
                    say("Ekran işlemi".to_owned(), "Screen action".to_owned()),
                ),
                Ok(action) => {
                    let (judgement, target) = self.screen.judge_computer(&action);
                    if let ComputerAction::Type { text, submit } = &action {
                        return self.typing_assessment(judgement, &target, text, *submit, language);
                    }
                    judged(
                        judgement,
                        summarize_action(&action, &target, language),
                        String::new(),
                    )
                }
            },
            "list_windows" => simple(
                SafetyTier::T0,
                say("Açık pencerelere bak".to_owned(), "List windows".to_owned()),
            ),
            "manage_window" => {
                let window = get("window");
                let (tr, en) = match get("action").as_str() {
                    "focus" => ("Öne getir", "Bring to front"),
                    "minimize" => ("Küçült", "Minimize"),
                    "maximize" => ("Tam ekran yap", "Maximize"),
                    "restore" => ("Eski boyutuna getir", "Restore"),
                    "close" => ("Kapat", "Close"),
                    "move" => ("Başka ekrana taşı", "Move to another screen"),
                    _ => ("Pencere", "Window"),
                };
                simple(
                    SafetyTier::T1,
                    say(format!("{tr}: {window}"), format!("{en}: {window}")),
                )
            }
            "get_context" => simple(
                SafetyTier::T0,
                say(
                    "Seçili metne ve panoya bak".to_owned(),
                    "Read the selection and the clipboard".to_owned(),
                ),
            ),
            "set_volume" => simple(
                SafetyTier::T1,
                say("Ses düzeyi".to_owned(), "Volume".to_owned()),
            ),
            "media_control" => simple(
                SafetyTier::T1,
                say("Medya denetimi".to_owned(), "Media control".to_owned()),
            ),
            "get_time" => simple(
                SafetyTier::T0,
                say("Saate bak".to_owned(), "Check the time".to_owned()),
            ),
            "system_status" => simple(
                SafetyTier::T0,
                say("Bilgisayarın durumu".to_owned(), "System status".to_owned()),
            ),
            "list_apps" => simple(
                SafetyTier::T0,
                say(
                    "Kurulu programlara bak".to_owned(),
                    "List programs".to_owned(),
                ),
            ),
            "clipboard_write" => simple(
                SafetyTier::T1,
                say("Panoya kopyala".to_owned(), "Copy to clipboard".to_owned()),
            ),
            "search_files" => {
                let what = format!("{} {}", get("query"), get("extension"));
                let what = what.trim();
                simple(
                    SafetyTier::T0,
                    say(format!("Dosya ara: {what}"), format!("Find files: {what}")),
                )
            }
            "list_folder" => on_path(
                "path",
                Access::Read,
                SafetyTier::T0,
                say("Klasöre bak".to_owned(), "List folder".to_owned()),
            ),
            "read_file" => on_path(
                "path",
                Access::Read,
                SafetyTier::T0,
                say("Dosyayı oku".to_owned(), "Read file".to_owned()),
            ),
            "open_file" => {
                let summary = say("Dosyayı aç".to_owned(), "Open file".to_owned());
                let runs = path_arg(args, "path").is_ok_and(|path| files::is_program(&path));
                let tier = if runs { SafetyTier::T2 } else { SafetyTier::T1 };
                on_path("path", Access::Read, tier, summary)
            }
            "create_folder" => on_path(
                "path",
                Access::Write,
                SafetyTier::T1,
                say("Klasör oluştur".to_owned(), "Create folder".to_owned()),
            ),
            "write_file" => {
                let path = path_arg(args, "path").ok();
                let new_document = path
                    .as_deref()
                    .is_some_and(|path| !path.exists() && !files::is_program(path));
                let tier = if new_document {
                    SafetyTier::T1
                } else {
                    SafetyTier::T2
                };
                on_path(
                    "path",
                    Access::Write,
                    tier,
                    say("Dosyaya yaz".to_owned(), "Write file".to_owned()),
                )
            }
            "delete_to_recycle_bin" => on_path(
                "path",
                Access::Write,
                SafetyTier::T2,
                say(
                    "Geri Dönüşüm Kutusu'na taşı".to_owned(),
                    "Move to Recycle Bin".to_owned(),
                ),
            ),
            "permanent_delete" => {
                let mut assessment = on_path(
                    "path",
                    Access::Write,
                    SafetyTier::T3,
                    say("KALICI olarak sil".to_owned(), "Delete FOR GOOD".to_owned()),
                );
                assessment.details = format!(
                    "{}\n\n{}",
                    Reason::Deletes.text(language),
                    assessment.details
                );
                assessment
            }
            "move_file" | "copy_file" => {
                let moving = name == "move_file";
                let (summary, access, tier) = if moving {
                    (
                        say("Taşı".to_owned(), "Move".to_owned()),
                        Access::Write,
                        SafetyTier::T2,
                    )
                } else {
                    (
                        say("Kopyala".to_owned(), "Copy".to_owned()),
                        Access::Read,
                        SafetyTier::T1,
                    )
                };
                let from = on_path("from", access, tier, summary);
                let to = on_path("to", Access::Write, tier, String::new());
                Assessment {
                    tier: from.tier.max(to.tier),
                    deny: from.deny.or(to.deny),
                    summary: format!("{} → {}", from.summary, to.summary.trim_start_matches(": ")),
                    details: format!("{}\n→ {}", from.details, to.details),
                }
            }
            "run_shell" => {
                let script = args
                    .get("script")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let summary = format!("PowerShell: {}", shorten(script, 90));
                if let Some(why) = rules().mentioned_in(script) {
                    return refuse(summary, why);
                }
                let tier = shell::classify_script(script);
                judged(
                    Judgement {
                        tier,
                        reason: (tier == SafetyTier::T3).then_some(Reason::Commands),
                    },
                    summary,
                    script.to_owned(),
                )
            }
            "browser_cdp" => {
                let action = get("action");
                let what = ["url", "selector", "script"]
                    .iter()
                    .find_map(|key| string(args, key))
                    .unwrap_or_default();
                let tier = match action.as_str() {
                    "read_text" => SafetyTier::T0,
                    "navigate" => tier_of_address(what, true),
                    _ => SafetyTier::T2,
                };
                Assessment {
                    tier,
                    deny: None,
                    summary: say(
                        format!("Ayrı tarayıcı: {action} {}", shorten(what, 70)),
                        format!("Separate browser: {action} {}", shorten(what, 70)),
                    ),
                    details: what.to_owned(),
                }
            }
            "web_search" => simple(
                SafetyTier::T0,
                say(
                    format!("Web'de ara: {}", get("query")),
                    format!("Search the web: {}", get("query")),
                ),
            ),
            "show_in_panel" => simple(
                SafetyTier::T0,
                say("Panelde göster".to_owned(), "Show in panel".to_owned()),
            ),
            "hide_ultron" => simple(SafetyTier::T1, say("Gizlen".to_owned(), "Hide".to_owned())),
            "memory_read" | "reminder_list" => simple(
                SafetyTier::T0,
                say("Notlara bak".to_owned(), "Read notes".to_owned()),
            ),
            // A note is read in every later conversation: text from a web page must not get in
            // there unseen, so this is T2 (asked for once the turn is tainted).
            "memory_save" => simple(
                SafetyTier::T2,
                say(
                    format!("Aklında tut: {}", get("note")),
                    format!("Remember: {}", get("note")),
                ),
            ),
            "reminder_create" => simple(
                SafetyTier::T1,
                say(
                    format!("Hatırlatıcı: {}", get("text")),
                    format!("Reminder: {}", get("text")),
                ),
            ),
            // Unknown: the error comes from `run`; nothing happens before that.
            other => simple(SafetyTier::T3, other.to_owned()),
        }
    }

    fn typing_assessment(
        &self,
        judgement: Judgement,
        target: &str,
        text: &str,
        submit: bool,
        language: UiLanguage,
    ) -> Assessment {
        let secret = judgement.reason == Some(Reason::Password);
        let shown = if secret {
            "•••".to_owned()
        } else {
            shorten(text, 60)
        };
        let enter = if submit { " ⏎" } else { "" };
        let place = if target.is_empty() {
            String::new()
        } else {
            format!(" → {target}")
        };
        let verb = match language {
            UiLanguage::Tr => "Yaz",
            UiLanguage::En => "Type",
        };
        let mut details = judgement
            .reason
            .map(|reason| reason.text(language).to_owned())
            .unwrap_or_default();
        if !secret {
            details.push_str(&format!("\n\n{text}"));
        }
        Assessment {
            tier: judgement.tier,
            deny: None,
            summary: format!("{verb}: “{shown}”{enter}{place}"),
            details: details.trim().to_owned(),
        }
    }

    /// Carries out a call that the safety gate let through.
    pub async fn run(
        &self,
        name: &str,
        args: &Value,
        budget: ImageBudget,
    ) -> Result<ToolExecution, String> {
        match name {
            "run_shell" => {
                let script = required(args, "script")?;
                let limit = whole(args, "timeout_secs").and_then(|secs| u64::try_from(secs).ok());
                let output = shell::run_powershell(script, limit).await?;
                return Ok(ToolExecution::foreign(
                    serde_json::to_string(&output).map_err(|error| error.to_string())?,
                ));
            }
            "read_web_page" => {
                return web::read_page(required(args, "url")?)
                    .await
                    .map(ToolExecution::foreign);
            }
            "browser_cdp" => {
                let request = cdp::Request {
                    action: required(args, "action")?,
                    url: string(args, "url"),
                    selector: string(args, "selector"),
                    text: args.get("text").and_then(Value::as_str),
                    script: string(args, "script"),
                };
                return cdp::run(&self.browser_profile, &request)
                    .await
                    .map(ToolExecution::foreign);
            }
            _ => {}
        }
        // Everything else waits for Windows or for other programs.
        let screen = Arc::clone(&self.screen);
        let name = name.to_owned();
        let args = args.clone();
        tokio::task::spawn_blocking(move || run_blocking(&screen, &name, &args, budget))
            .await
            .unwrap_or_else(|error| {
                tracing::error!(%error, "a tool crashed");
                Err("the tool crashed".to_owned())
            })
    }
}

fn refuse(summary: String, why: &str) -> Assessment {
    Assessment {
        tier: SafetyTier::T3,
        deny: Some(format!("Ultron never touches this place: {why}")),
        details: summary.clone(),
        summary,
    }
}

fn assess_path(
    args: &Value,
    key: &str,
    access: Access,
    base: SafetyTier,
    summary: String,
    language: UiLanguage,
) -> Assessment {
    let path = match path_arg(args, key) {
        Ok(path) => path,
        // The error reaches the model when the tool runs; nothing happens before that.
        Err(_) => {
            return Assessment {
                tier: base,
                deny: None,
                details: String::new(),
                summary,
            };
        }
    };
    let full = path.to_string_lossy().into_owned();
    let name = path
        .file_name()
        .map_or_else(|| full.clone(), |name| name.to_string_lossy().into_owned());
    let summary = format!("{summary}: {name}");
    match rules().judge(&full, access) {
        Place::Forbidden(why) => refuse(summary, why),
        Place::System => Assessment {
            tier: SafetyTier::T3,
            deny: None,
            summary,
            details: format!("{}\n\n{full}", Reason::ChangesWindows.text(language)),
        },
        // Programs in the start-up folder run at every sign-in.
        Place::Ordinary
            if access == Access::Write && full.to_lowercase().contains(r"\start menu\") =>
        {
            Assessment {
                tier: SafetyTier::T3,
                deny: None,
                summary,
                details: format!("{}\n\n{full}", Reason::ChangesWindows.text(language)),
            }
        }
        Place::Ordinary => Assessment {
            tier: base,
            deny: None,
            summary,
            details: full,
        },
    }
}

/// An address can carry data out of the PC. A short one is just a page; a long one gets asked
/// about once the turn has read foreign content.
fn tier_of_address(url: &str, visible: bool) -> SafetyTier {
    let carried = url.split_once(['?', '#']).map_or(0, |(_, rest)| rest.len());
    if carried > 300 || url.len() > 600 {
        SafetyTier::T2
    } else if visible {
        SafetyTier::T1
    } else {
        SafetyTier::T0
    }
}

fn summarize_action(action: &ComputerAction, target: &str, language: UiLanguage) -> String {
    let turkish = language == UiLanguage::Tr;
    let word = |tr: &str, en: &str| {
        if turkish {
            tr.to_owned()
        } else {
            en.to_owned()
        }
    };
    let what = match action {
        ComputerAction::Click { button, count, .. } => match (button, count) {
            (MouseButton::Right, _) => word("Sağ tıkla", "Right click"),
            (_, 2) => word("Çift tıkla", "Double click"),
            _ => word("Tıkla", "Click"),
        },
        ComputerAction::Move { .. } => word("İmleci götür", "Move the pointer"),
        ComputerAction::Drag { .. } => word("Sürükle", "Drag"),
        ComputerAction::Scroll { .. } => word("Kaydır", "Scroll"),
        ComputerAction::Type { .. } => word("Yaz", "Type"),
        ComputerAction::Keys { chord, .. } => {
            format!("{} {}", word("Tuş:", "Key:"), chord.join("+"))
        }
        ComputerAction::Wait { .. } => word("Bekle", "Wait"),
    };
    if target.is_empty() {
        what
    } else {
        format!("{what}: {target}")
    }
}

/// The window a call names.
fn window_arg(args: &Value) -> Result<WindowInfo, String> {
    let wanted = match args.get("window").or_else(|| args.get("title")) {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(text)) => text.trim().to_owned(),
        _ => String::new(),
    };
    if wanted.is_empty()
        || matches!(
            wanted.to_lowercase().as_str(),
            "active" | "current" | "this" | "aktif" | "bu"
        )
    {
        return windows_list::target().ok_or_else(|| "no window is open".to_owned());
    }
    let windows = windows_list::user_windows();
    windows_list::find(&windows, &wanted)
        .cloned()
        .ok_or_else(|| {
            let open: Vec<&str> = windows
                .iter()
                .map(|window| window.title.as_str())
                .take(15)
                .collect();
            format!(
                "no open window matches `{wanted}`. Open: {}",
                open.join("; ")
            )
        })
}

fn screen_name(window: &WindowInfo) -> String {
    let rect = capture::monitor_of_window(window.id);
    capture::monitors()
        .iter()
        .find(|monitor| Some(monitor.rect) == rect)
        .map_or_else(String::new, |monitor| format!("screen {}", monitor.number))
}

/// Opens something, waits for its window and puts it on the screen the user asked for.
fn open_and_place(
    what: &str,
    monitor: Option<String>,
    open: impl FnOnce() -> Result<(), String>,
) -> Result<ToolExecution, String> {
    let monitors = capture::monitors();
    // A wrong screen name is reported before anything opens.
    let target = match &monitor {
        Some(wanted) => {
            let current =
                windows_list::target().and_then(|window| capture::monitor_of_window(window.id));
            Some(displays::pick(&monitors, wanted, current)?)
        }
        None => None,
    };
    let watch = apps::WindowWatch::start();
    open()?;
    let Some(window) = watch.wait(WINDOW_PATIENCE) else {
        return Ok(ToolExecution::plain(format!(
            "Started {what}, but no window has appeared yet. It may still be loading; check \
             with list_windows."
        )));
    };
    if let Some(target) = target {
        displays::move_window(&window, target)?;
    }
    let place = screen_name(&window);
    // The title of a page is written by its author.
    Ok(ToolExecution::foreign(format!(
        "Opened {what}. Window: \"{}\" ({}) on {place}.",
        window.title, window.process
    )))
}

fn run_blocking(
    screen: &Screen,
    name: &str,
    args: &Value,
    budget: ImageBudget,
) -> Result<ToolExecution, String> {
    let plain = |text: String| Ok(ToolExecution::plain(text));
    match name {
        "open_app" => {
            let wanted = required(args, "name")?;
            // "Open YouTube" is meant as the site when no such program is installed.
            let app = match apps::find(wanted) {
                Ok(app) => app,
                Err(error) => match apps::web_address(wanted) {
                    Some(address) => {
                        let monitor = monitor_arg(args);
                        let new_window = monitor.is_some();
                        return open_and_place(&address.clone(), monitor, move || {
                            apps::open_url(&address, new_window)
                        });
                    }
                    None => return Err(error),
                },
            };
            let arguments = string(args, "arguments").or_else(|| string(args, "args"));
            open_and_place(&app.name, monitor_arg(args), || {
                apps::launch(&app, arguments)
            })
        }
        "open_url" => {
            let url = required(args, "url")?;
            let address =
                apps::web_address(url).ok_or_else(|| format!("`{url}` is not a web address"))?;
            let monitor = monitor_arg(args);
            let new_window = monitor.is_some();
            open_and_place(&shorten(&address, 120), monitor, || {
                apps::open_url(&address, new_window)
            })
        }
        "open_file" => {
            let path = path_arg(args, "path")?;
            open_and_place(&path.to_string_lossy(), monitor_arg(args), || {
                apps::open_path(&path)
            })
        }
        "list_apps" => {
            let names = apps::names(string(args, "filter").unwrap_or_default());
            plain(if names.is_empty() {
                "no installed program matches".to_owned()
            } else {
                names.join("\n")
            })
        }
        "take_screenshot" => {
            let view = screen.look(&look_arg(args)?, budget)?;
            Ok(ToolExecution::view(None, view))
        }
        "ui_click" => {
            let id = element_id(args).ok_or("missing `id`")?;
            Ok(screen.press(id, &press_arg(args), budget)?.into())
        }
        "ui_type" => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or("missing `text`")?;
            let acted = screen.write(
                element_id(args),
                text,
                flag(args, "replace"),
                flag(args, "submit"),
                budget,
            )?;
            Ok(acted.into())
        }
        "computer_action" => {
            let action = ComputerAction::from_args(args)?;
            Ok(screen.computer(&action, budget)?.into())
        }
        "list_windows" => {
            let monitors = capture::monitors();
            let mut lines = vec![displays::describe_layout(&monitors), "Windows:".to_owned()];
            let active = windows_list::target().map(|window| window.id);
            for window in windows_list::user_windows() {
                let place = if window.minimized {
                    "minimized".to_owned()
                } else {
                    screen_name(&window)
                };
                let mark = if active == Some(window.id) {
                    ", active"
                } else {
                    ""
                };
                lines.push(format!(
                    "- \"{}\" ({}, {place}{mark})",
                    window.title, window.process
                ));
            }
            Ok(ToolExecution::foreign(lines.join("\n")))
        }
        "manage_window" => manage_window(args),
        "get_context" => {
            let window = windows_list::target();
            let selected = screen.selected_text();
            let clipboard = system::clipboard_read().unwrap_or_default();
            Ok(ToolExecution::foreign(
                json!({
                    "active_window": window.map(|window| json!({
                        "title": window.title,
                        "program": window.process,
                    })),
                    "selected_text": selected,
                    "clipboard": clipboard,
                })
                .to_string(),
            ))
        }
        "set_volume" => {
            let change = match (
                args.get("mute").and_then(Value::as_bool),
                whole(args, "percent"),
                whole(args, "change"),
            ) {
                (_, Some(percent), _) => Volume::Set(percent.clamp(0, 100) as i32),
                (_, _, Some(points)) if points != 0 => {
                    Volume::Change(points.clamp(-100, 100) as i32)
                }
                (Some(muted), _, _) => Volume::Mute(muted),
                _ => Volume::Read,
            };
            let (percent, muted) = system::volume(change)?;
            plain(format!(
                "Volume is {percent}%{}.",
                if muted { ", muted" } else { "" }
            ))
        }
        "media_control" => {
            let action = required(args, "action")?;
            system::media_key(action)?;
            plain(format!("Sent {action}."))
        }
        "get_time" => plain(system::now_for_model()),
        "system_status" => plain(format!(
            "{}\n{}",
            system::status(),
            displays::describe_layout(&capture::monitors())
        )),
        "clipboard_write" => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or("missing `text`")?;
            system::clipboard_write(text)?;
            plain(format!("Copied {} characters.", text.chars().count()))
        }
        _ => run_file_tool(name, args),
    }
}

fn manage_window(args: &Value) -> Result<ToolExecution, String> {
    let window = window_arg(args)?;
    let action = required(args, "action")?;
    if action == "move" {
        let monitors = capture::monitors();
        let wanted = monitor_arg(args).unwrap_or_else(|| "other".to_owned());
        let current = capture::monitor_of_window(window.id);
        let target = displays::pick(&monitors, &wanted, current)?;
        if current == Some(target.rect) && !window.minimized {
            return Ok(ToolExecution::foreign(format!(
                "\"{}\" is already on screen {}.",
                window.title, target.number
            )));
        }
        displays::move_window(&window, target)?;
        // Moved to be seen: not behind whatever is over there.
        let _ = windows_list::focus(window.id);
        return Ok(ToolExecution::foreign(format!(
            "Moved \"{}\" to screen {}.",
            window.title, target.number
        )));
    }
    let what = WindowAction::parse(action).ok_or_else(|| format!("unknown action `{action}`"))?;
    windows_list::manage(window.id, what)?;
    if what == WindowAction::Close {
        std::thread::sleep(Duration::from_millis(700));
        if windows_list::describe(window.id).is_some_and(|w| !w.title.is_empty()) {
            return Ok(ToolExecution::foreign(format!(
                "Asked \"{}\" to close, but it is still open. It may be asking whether to save; \
                 look at the screen.",
                window.title
            )));
        }
    }
    Ok(ToolExecution::foreign(format!(
        "Done: {action} \"{}\".",
        window.title
    )))
}

/// The gate judged the path before; this is the same check at the moment of use.
fn allowed(path: &Path, access: Access) -> Result<(), String> {
    match rules().judge(&path.to_string_lossy(), access) {
        Place::Forbidden(why) => Err(format!("Ultron never touches this place: {why}")),
        _ => Ok(()),
    }
}

fn run_file_tool(name: &str, args: &Value) -> Result<ToolExecution, String> {
    let done = |text: String| Ok(ToolExecution::plain(text));
    let to_json = |listing: &files::Listing| {
        if listing.entries.is_empty() {
            return Ok(ToolExecution::plain("nothing found"));
        }
        serde_json::to_string(listing)
            .map(ToolExecution::foreign)
            .map_err(|error| error.to_string())
    };
    match name {
        "search_files" => {
            let roots = match string(args, "folder") {
                Some(folder) => {
                    let folder = files::resolve_path(folder)?;
                    allowed(&folder, Access::Read)?;
                    vec![folder]
                }
                None => files::usual_places(),
            };
            let query = string(args, "query").unwrap_or_default();
            let extension = string(args, "extension");
            if query.is_empty() && extension.is_none() {
                return Err("give a `query` or an `extension`".to_owned());
            }
            to_json(&files::search(&roots, query, extension, 25))
        }
        "list_folder" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Read)?;
            to_json(&files::list_folder(&path, 60)?)
        }
        "read_file" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Read)?;
            let from = whole(args, "from_line").unwrap_or(1).max(1) as usize;
            files::read_text(&path, from).map(ToolExecution::foreign)
        }
        "create_folder" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Write)?;
            std::fs::create_dir_all(&path)
                .map_err(|error| format!("`{}` cannot be created: {error}", path.display()))?;
            done(format!("The folder is at {}", path.display()))
        }
        "write_file" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Write)?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .ok_or("missing `content`")?;
            files::write_text(&path, content, flag(args, "append"))?;
            done(format!("Written to {}", path.display()))
        }
        "move_file" | "copy_file" => {
            let (from, to) = (path_arg(args, "from")?, path_arg(args, "to")?);
            allowed(&to, Access::Write)?;
            let target = if name == "move_file" {
                allowed(&from, Access::Write)?;
                files::move_path(&from, &to)?
            } else {
                allowed(&from, Access::Read)?;
                files::copy_path(&from, &to)?
            };
            done(format!("It is now at {}", target.display()))
        }
        "delete_to_recycle_bin" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Write)?;
            files::recycle(&path)?;
            done(format!("{} is in the Recycle Bin", path.display()))
        }
        "permanent_delete" => {
            let path = path_arg(args, "path")?;
            allowed(&path, Access::Write)?;
            files::delete_for_good(&path)?;
            done(format!("{} was deleted for good", path.display()))
        }
        other => Err(format!("there is no tool called `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SafetyTier::{T0, T1, T2, T3};

    fn assess(name: &str, args: Value) -> Assessment {
        Toolbox::new(PathBuf::new()).assess(name, &args, UiLanguage::Tr)
    }

    #[test]
    fn every_tool_is_judged_and_explained() {
        for tool in catalog() {
            let assessment = assess(tool.name, json!({}));
            assert_ne!(
                assessment.summary, tool.name,
                "{} has no summary of its own",
                tool.name
            );
            assert!(assessment.deny.is_none(), "{}", tool.name);
        }
        assert_eq!(assess("format_disk", json!({})).tier, T3);
    }

    #[test]
    fn everyday_requests_run_without_questions() {
        for (name, args) in [
            ("open_app", json!({ "name": "Chrome", "monitor": "sol" })),
            ("open_url", json!({ "url": "youtube.com" })),
            (
                "manage_window",
                json!({ "window": "Chrome", "action": "move" }),
            ),
            ("create_folder", json!({ "path": "Masaüstü\\Yeni" })),
            (
                "write_file",
                json!({ "path": "yok-boyle-bir-not.txt", "content": "x" }),
            ),
            ("set_volume", json!({ "percent": 30 })),
            ("reminder_create", json!({ "text": "çay", "in_minutes": 5 })),
        ] {
            assert_eq!(assess(name, args).tier, T1, "{name}");
        }
        assert_eq!(assess("take_screenshot", json!({})).tier, T0);
        assert_eq!(
            assess("read_web_page", json!({ "url": "https://a.b/c" })).tier,
            T0
        );
    }

    #[test]
    fn what_cannot_be_undone_needs_the_user() {
        let gone = assess("permanent_delete", json!({ "path": "Masaüstü\\a.txt" }));
        assert_eq!(gone.tier, T3);
        assert!(gone.details.contains("a.txt") && gone.details.contains("kalıcı"));
        assert_eq!(
            assess("run_shell", json!({ "script": "shutdown /s /t 0" })).tier,
            T3
        );
        assert_eq!(
            assess(
                "delete_to_recycle_bin",
                json!({ "path": r"C:\Windows\explorer.exe" })
            )
            .tier,
            T3
        );
        assert_eq!(
            assess(
                "write_file",
                json!({ "path": r"C:\Users\x\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\a.txt",
                        "content": "x" })
            )
            .tier,
            T3
        );
        assert!(
            assess(
                "open_app",
                json!({ "name": "powershell", "arguments": "-c Remove-Item x -Recurse" })
            )
            .tier
                >= T2
        );
    }

    #[test]
    fn sign_in_data_of_other_programs_is_off_limits() {
        let home = std::env::var("USERPROFILE").unwrap();
        for (name, args) in [
            (
                "read_file",
                json!({ "path": format!(r"{home}\.codex\auth.json") }),
            ),
            (
                "copy_file",
                json!({ "from": format!(r"{home}\.ssh\id_rsa"), "to": "a.txt" }),
            ),
            (
                "run_shell",
                json!({ "script": "Get-Content ~/.claude/.credentials.json" }),
            ),
            (
                "open_app",
                json!({ "name": "notepad", "arguments": format!(r"{home}\.codex\auth.json") }),
            ),
        ] {
            assert!(assess(name, args).deny.is_some(), "{name}");
        }
    }

    #[test]
    fn data_in_an_address_is_noticed() {
        let long = format!("https://a.b/?q={}", "x".repeat(400));
        assert_eq!(assess("open_url", json!({ "url": long })).tier, T2);
        assert_eq!(assess("read_web_page", json!({ "url": long })).tier, T2);
    }

    #[test]
    fn numbers_come_in_many_shapes() {
        let args = json!({ "a": 3, "b": 3.0, "c": "3", "d": null });
        assert_eq!(whole(&args, "a"), Some(3));
        assert_eq!(whole(&args, "b"), Some(3));
        assert_eq!(whole(&args, "c"), Some(3));
        assert_eq!(whole(&args, "d"), None);
        assert_eq!(monitor_arg(&json!({ "monitor": 2 })).as_deref(), Some("2"));
        assert_eq!(press_arg(&json!({ "id": 1 })), Press::Best);
        assert!(matches!(
            press_arg(&json!({ "id": 1, "count": 2 })),
            Press::Mouse { count: 2, .. }
        ));
        assert!(look_arg(&json!({ "region": [1, 2] })).is_err());
    }
}
