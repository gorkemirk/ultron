//! Finding and starting programs, and opening web addresses and documents.
//!
//! The catalog is the one the Start menu uses (`shell:AppsFolder`): desktop programs and Store
//! apps under the names this Windows shows, in its own language.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ultron_core::text::{fold_tr, fuzzy_similarity};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, BHID_EnumItems, FOLDERID_AppsFolder,
    IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::windows_list::{self, WindowId, WindowInfo};

/// `System.Link.TargetParsingPath`: the program file behind a Start menu entry.
const TARGET_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// What the shell starts: `shell:AppsFolder\…`, a program name or a `scheme:`.
    target: String,
    /// The program file, when there is one. Needed to pass it arguments.
    program: Option<String>,
}

/// Other names for programs: what people say → what to look for in the catalog → what to start
/// when the catalog does not have it.
const ALIASES: &[(&[&str], &[&str], &str)] = &[
    (
        &["not defteri", "notepad", "notlar"],
        &["not defteri", "notepad"],
        "notepad.exe",
    ),
    (
        &["hesap makinesi", "calculator", "calc"],
        &["hesap makinesi", "calculator"],
        "calc.exe",
    ),
    (
        &["ayarlar", "settings", "windows ayarlari"],
        &["ayarlar", "settings"],
        "ms-settings:",
    ),
    (
        &[
            "dosya gezgini",
            "explorer",
            "file explorer",
            "dosyalar",
            "bilgisayarim",
        ],
        &["dosya gezgini", "file explorer"],
        "explorer.exe",
    ),
    (
        &["gorev yoneticisi", "task manager"],
        &["gorev yoneticisi", "task manager"],
        "taskmgr.exe",
    ),
    (
        &["denetim masasi", "control panel"],
        &["denetim masasi", "control panel"],
        "control.exe",
    ),
    (
        &["chrome", "google", "google chrome"],
        &["google chrome"],
        "chrome.exe",
    ),
    (
        &["edge", "microsoft edge"],
        &["microsoft edge"],
        "msedge.exe",
    ),
    (&["firefox"], &["firefox", "mozilla firefox"], "firefox.exe"),
    (
        &["terminal", "komut satiri", "windows terminal"],
        &["terminal", "windows terminal"],
        "wt.exe",
    ),
    (
        &["cmd", "komut istemi", "command prompt"],
        &["komut istemi", "command prompt"],
        "cmd.exe",
    ),
    (
        &["vs code", "vscode", "visual studio code", "code"],
        &["visual studio code"],
        "code",
    ),
    (&["paint", "resim cizme"], &["paint"], "mspaint.exe"),
    (
        &["ekran alintisi araci", "snipping tool"],
        &["ekran alintisi araci", "snipping tool"],
        "ms-screenclip:",
    ),
    (&["word"], &["word", "microsoft word"], "winword.exe"),
    (&["excel"], &["excel", "microsoft excel"], "excel.exe"),
    (
        &["powerpoint"],
        &["powerpoint", "microsoft powerpoint"],
        "powerpnt.exe",
    ),
    (&["outlook"], &["outlook", "outlook classic"], "outlook.exe"),
    (
        &["takvim", "calendar"],
        &["takvim", "calendar"],
        "outlookcal:",
    ),
    (
        &["kamera", "camera"],
        &["kamera", "camera"],
        "microsoft.windows.camera:",
    ),
    (
        &["magaza", "microsoft store", "store"],
        &["microsoft store"],
        "ms-windows-store:",
    ),
    (&["spotify"], &["spotify"], "spotify:"),
    (&["whatsapp"], &["whatsapp"], "whatsapp:"),
    (&["telegram"], &["telegram", "telegram desktop"], "tg:"),
    (&["discord"], &["discord"], "discord:"),
    (&["steam"], &["steam"], "steam:"),
];

/// Runs `work` on a thread of its own with COM in the mode the shell wants.
fn with_shell<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        // SAFETY: balanced on this thread; everything `work` creates is dropped inside it.
        unsafe {
            let ready = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let result = work();
            if ready.is_ok() {
                CoUninitialize();
            }
            result
        }
    })
    .join()
    .ok()
}

/// Everything the Start menu knows.
fn read_catalog() -> Vec<App> {
    with_shell(|| {
        let mut apps = Vec::new();
        // SAFETY: calls on live COM objects; every returned string is freed once by `name_of`.
        unsafe {
            let Ok(folder) =
                SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            else {
                return apps;
            };
            let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            else {
                return apps;
            };
            loop {
                let mut item = [None];
                if items.Next(&mut item, None).is_err() {
                    break;
                }
                let [Some(item)] = item else { break };
                let (Some(name), Some(id)) = (
                    name_of(&item, SIGDN_NORMALDISPLAY),
                    name_of(&item, SIGDN_PARENTRELATIVEPARSING),
                ) else {
                    continue;
                };
                let program = item
                    .cast::<IShellItem2>()
                    .and_then(|item| item.GetString(&TARGET_PATH))
                    .ok()
                    .and_then(take_string)
                    .filter(|path| path.to_lowercase().ends_with(".exe"));
                apps.push(App {
                    name,
                    target: format!(r"shell:AppsFolder\{id}"),
                    program,
                });
            }
        }
        apps
    })
    .unwrap_or_default()
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn name_of(item: &IShellItem, form: SIGDN) -> Option<String> {
    // SAFETY: the call returns a string that becomes ours.
    unsafe { item.GetDisplayName(form) }
        .ok()
        .and_then(take_string)
}

/// Copies and frees a string the shell allocated for us.
fn take_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: a terminated string owned by us, freed exactly once.
    unsafe {
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

/// The catalog, read again when it is old.
fn catalog(max_age: Duration) -> Vec<App> {
    static CACHE: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((read_at, apps)) = cache.as_ref()
        && read_at.elapsed() < max_age
    {
        return apps.clone();
    }
    let apps = read_catalog();
    tracing::debug!(count = apps.len(), "read the Start menu catalog");
    *cache = Some((Instant::now(), apps.clone()));
    apps
}

/// How well a catalog name answers a query, both folded. 0 is no match.
fn score(query: &str, name: &str) -> f32 {
    if name == query {
        return 1.0;
    }
    let query_words: Vec<&str> = query.split(' ').collect();
    let name_words: Vec<&str> = name.split(' ').collect();
    // An uninstaller or a manual carries the program's name too.
    const COMPANIONS: &[&str] = &[
        "uninstall",
        "kaldir",
        "help",
        "yardim",
        "readme",
        "manual",
        "documentation",
        "website",
        "release",
        "faq",
    ];
    if name_words
        .iter()
        .any(|word| COMPANIONS.contains(word) && !query_words.contains(word))
    {
        return 0.0;
    }
    let extra = name_words.len().saturating_sub(query_words.len()) as f32;
    // "photoshop" for "Adobe Photoshop 2026": whole words, or a word cut short.
    if query_words.iter().all(|word| name_words.contains(word)) {
        return 0.95 - (extra * 0.02).min(0.15);
    }
    if query.len() >= 3
        && query_words
            .iter()
            .all(|word| name_words.iter().any(|part| part.starts_with(word)))
    {
        return 0.88 - (extra * 0.02).min(0.15);
    }
    // "spotify uygulaması": the whole program name was said among other words.
    if name.len() >= 3 && format!(" {query} ").contains(&format!(" {name} ")) {
        return 0.84;
    }
    // Written together or apart: "whats app", "vscode".
    if query.len() >= 5 && query.replace(' ', "") == name.replace(' ', "") {
        return 0.97;
    }
    let likeness = fuzzy_similarity(query, name);
    if likeness >= 0.8 { likeness * 0.9 } else { 0.0 }
}

fn best<'a>(apps: &'a [App], query: &str) -> Option<(&'a App, f32)> {
    let mut found: Option<(&App, f32)> = None;
    for app in apps {
        let value = score(query, &fold_tr(&app.name));
        if value >= 0.7 && found.is_none_or(|(_, highest)| value > highest) {
            found = Some((app, value));
        }
    }
    found
}

/// Finds the program a person means.
fn find_in(apps: &[App], wanted: &str) -> Option<App> {
    let query = fold_tr(wanted);
    if query.is_empty() {
        return None;
    }
    let alias = ALIASES
        .iter()
        .find(|(names, _, _)| names.contains(&query.as_str()));
    if let Some((_, official, fallback)) = alias {
        let by_name = official
            .iter()
            .find_map(|name| best(apps, name).filter(|(_, score)| *score >= 0.9));
        return Some(by_name.map_or_else(
            || App {
                name: wanted.trim().to_owned(),
                target: (*fallback).to_owned(),
                program: None,
            },
            |(app, _)| app.clone(),
        ));
    }
    best(apps, &query).map(|(app, _)| app.clone())
}

/// Finds the program a person means, reading the Start menu again before giving up.
pub fn find(wanted: &str) -> Result<App, String> {
    if let Some(app) = find_in(&catalog(Duration::from_secs(600)), wanted) {
        return Ok(app);
    }
    let apps = catalog(Duration::from_secs(5));
    if let Some(app) = find_in(&apps, wanted) {
        return Ok(app);
    }
    let query = fold_tr(wanted);
    let mut close: Vec<(f32, &str)> = apps
        .iter()
        .map(|app| {
            (
                fuzzy_similarity(&query, &fold_tr(&app.name)),
                app.name.as_str(),
            )
        })
        .filter(|(likeness, _)| *likeness > 0.45)
        .collect();
    close.sort_by(|a, b| b.0.total_cmp(&a.0));
    let hint = close
        .iter()
        .take(5)
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    Err(if hint.is_empty() {
        format!("no program called `{wanted}` is installed")
    } else {
        format!("no program called `{wanted}` is installed; similar names: {hint}")
    })
}

/// Names of installed programs that contain `filter`, sorted.
pub fn names(filter: &str) -> Vec<String> {
    let filter = fold_tr(filter);
    let mut names: Vec<String> = catalog(Duration::from_secs(600))
        .into_iter()
        .map(|app| app.name)
        .filter(|name| fold_tr(name).contains(&filter))
        .collect();
    names.sort_by_key(|name| fold_tr(name));
    names.dedup();
    names
}

/// Asks the shell to open something, without any dialog of its own on failure.
fn shell_open(target: &str, arguments: Option<&str>) -> Result<(), String> {
    let file = HSTRING::from(target);
    let arguments = arguments.map(HSTRING::from);
    let name = target.to_owned();
    with_shell(move || {
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: arguments
                .as_ref()
                .map_or(PCWSTR::null(), |text| PCWSTR(text.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: the strings outlive the call and the structure states its own size.
        unsafe { ShellExecuteExW(&mut request) }
            .map_err(|error| format!("`{name}` could not be opened: {error}"))
    })
    .unwrap_or_else(|| Err(format!("`{target}` could not be opened")))
}

/// Starts a program. With `arguments` its program file is started directly, because Start menu
/// entries do not pass any on.
pub fn launch(app: &App, arguments: Option<&str>) -> Result<(), String> {
    match (
        arguments.filter(|text| !text.trim().is_empty()),
        &app.program,
    ) {
        (Some(arguments), Some(program)) => shell_open(program, Some(arguments)),
        (Some(arguments), None) if !app.target.starts_with("shell:") => {
            shell_open(&app.target, Some(arguments))
        }
        (Some(_), None) => Err(format!("`{}` takes no arguments", app.name)),
        (None, program) => shell_open(&app.target, None).or_else(|error| match program {
            Some(program) => shell_open(program, None),
            None => Err(error),
        }),
    }
}

/// Opens a document with its program, or a folder in File Explorer.
pub fn open_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("`{}` does not exist", path.display()));
    }
    shell_open(&path.to_string_lossy(), None)
}

/// A web address ready to open; `None` when it is not one.
pub fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else if text.contains('.') && !text.contains([' ', '\\']) {
        format!("https://{text}")
    } else {
        return None;
    };
    let parsed = url::Url::parse(&with_scheme).ok()?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.has_host()).then(|| parsed.to_string())
}

/// Opens a web address in the user's browser; `new_window` where the browser supports asking.
pub fn open_url(address: &str, new_window: bool) -> Result<(), String> {
    let address =
        web_address(address).ok_or_else(|| format!("`{address}` is not a web address"))?;
    if new_window && let Some((browser, flag)) = default_browser().and_then(new_window_flag) {
        // The address is parsed, so it holds no quotes or spaces that could add arguments.
        return shell_open(&browser, Some(&format!("{flag} \"{address}\"")));
    }
    shell_open(&address, None)
}

fn new_window_flag(browser: String) -> Option<(String, &'static str)> {
    let file = browser.rsplit('\\').next()?.to_lowercase();
    match file.as_str() {
        "chrome.exe" | "msedge.exe" | "brave.exe" | "vivaldi.exe" | "opera.exe" => {
            Some((browser, "--new-window"))
        }
        "firefox.exe" | "zen.exe" => Some((browser, "-new-window")),
        _ => None,
    }
}

/// The program file behind `https`.
fn default_browser() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` says how long the buffer is, in characters.
    unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
    }
    .ok()
    .ok()?;
    let text = String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]);
    let text = text.trim_end_matches('\0');
    (!text.is_empty()).then(|| text.to_owned())
}

/// Notices the window that appears after something was opened.
pub struct WindowWatch {
    known: HashSet<WindowId>,
    front: Option<(WindowId, String)>,
}

impl WindowWatch {
    /// Call before opening.
    pub fn start() -> Self {
        WindowWatch {
            known: windows_list::user_windows()
                .iter()
                .map(|window| window.id)
                .collect(),
            front: front_window(),
        }
    }

    /// The window that opened, or the one that came to the front instead (a program that was
    /// already running, a new tab in a browser). Blocks.
    pub fn wait(&self, patience: Duration) -> Option<WindowInfo> {
        let started = Instant::now();
        let mut changed_front = None;
        while started.elapsed() < patience {
            std::thread::sleep(Duration::from_millis(120));
            let windows = windows_list::user_windows();
            if let Some(fresh) = windows.iter().find(|window| {
                // Splash screens are small and go away again.
                !self.known.contains(&window.id)
                    && !window.minimized
                    && window.rect.width > 240
                    && window.rect.height > 160
            }) {
                std::thread::sleep(Duration::from_millis(350));
                if let Some(settled) = windows_list::describe(fresh.id) {
                    return Some(settled);
                }
                continue;
            }
            let front = front_window();
            if front.is_some() && front != self.front {
                let (id, _) = front?;
                if windows.iter().any(|window| window.id == id) {
                    changed_front = Some(id);
                }
            }
            // A running program may still open a second window; give it a moment.
            if changed_front.is_some() && started.elapsed() > Duration::from_millis(1800) {
                break;
            }
        }
        changed_front.and_then(windows_list::describe)
    }
}

fn front_window() -> Option<(WindowId, String)> {
    let id = windows_list::foreground()?;
    Some((id, windows_list::describe(id)?.title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App {
            name: name.to_owned(),
            target: format!("shell:AppsFolder\\{name}"),
            program: None,
        }
    }

    fn installed() -> Vec<App> {
        [
            "Google Chrome",
            "Not Defteri",
            "Hesap Makinesi",
            "Adobe Photoshop 2026",
            "Uninstall Photoshop",
            "Visual Studio Code",
            "Visual Studio 2022",
            "WhatsApp",
            "Ses Kaydedicisi",
            "Obs Studio",
            "Paint",
        ]
        .map(app)
        .to_vec()
    }

    #[test]
    fn finds_what_people_call_programs() {
        let apps = installed();
        for (said, meant) in [
            ("chrome", "Google Chrome"),
            ("Notepad", "Not Defteri"),
            ("not defteri", "Not Defteri"),
            ("HESAP MAKİNESİ", "Hesap Makinesi"),
            ("photoshop", "Adobe Photoshop 2026"),
            ("vs code", "Visual Studio Code"),
            ("visual studio 2022", "Visual Studio 2022"),
            ("whats app", "WhatsApp"),
            ("ses kaydedici", "Ses Kaydedicisi"),
            ("obs", "Obs Studio"),
        ] {
            assert_eq!(
                find_in(&apps, said).map(|app| app.name).as_deref(),
                Some(meant),
                "{said}"
            );
        }
    }

    #[test]
    fn does_not_start_something_else_instead() {
        let apps = installed();
        // "int" is part of "Paint"; "studio kod" fits nothing well enough.
        for said in ["int", "blender", "", "e"] {
            assert_eq!(find_in(&apps, said), None, "{said}");
        }
    }

    #[test]
    fn a_known_program_starts_even_without_a_catalog() {
        assert_eq!(find_in(&[], "Not Defteri").unwrap().target, "notepad.exe");
        assert_eq!(find_in(&[], "ayarlar").unwrap().target, "ms-settings:");
    }

    #[test]
    fn only_web_addresses_are_web_addresses() {
        assert_eq!(
            web_address("youtube.com").as_deref(),
            Some("https://youtube.com/")
        );
        assert_eq!(
            web_address("http://a.b/c?d=e f").as_deref(),
            Some("http://a.b/c?d=e%20f")
        );
        for bad in [
            "file:///C:/x.exe",
            "javascript:alert(1)",
            "ms-settings:",
            r"C:\x.exe",
            "merhaba",
            "https://",
        ] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_start_menu_of_this_pc() {
        let apps = read_catalog();
        assert!(apps.len() > 5, "{} entries", apps.len());
        assert!(apps.iter().all(|app| !app.name.is_empty()));
    }
}
