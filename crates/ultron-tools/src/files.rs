//! Files and folders: finding, reading, writing, moving, deleting.
//!
//! Deleting means the Recycle Bin. Deleting for good is a separate function that only runs after
//! the user confirmed it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use ultron_core::text::fold_tr;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, KF_FLAG_DEFAULT, SHFILEOPSTRUCTW, SHFileOperationW, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR};

/// What a model gets to read at once.
const MAX_READ_BYTES: usize = 96 * 1024;
const SEARCH_TIME: Duration = Duration::from_secs(6);
const SEARCH_DEPTH: usize = 8;

/// The user's folders by the names people use for them.
const FOLDERS: &[(&[&str], GUID, &str)] = &[
    (
        &["masaustu", "desktop", "masaustum"],
        FOLDERID_Desktop,
        "Desktop",
    ),
    (
        &["indirilenler", "downloads", "indirilenlerim", "indirmeler"],
        FOLDERID_Downloads,
        "Downloads",
    ),
    (
        &["belgeler", "documents", "belgelerim", "dokumanlar"],
        FOLDERID_Documents,
        "Documents",
    ),
    (
        &["resimler", "pictures", "resimlerim", "fotograflar"],
        FOLDERID_Pictures,
        "Pictures",
    ),
    (&["muzik", "music", "muziklerim"], FOLDERID_Music, "Music"),
    (
        &["videolar", "videos", "videolarim"],
        FOLDERID_Videos,
        "Videos",
    ),
];

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from(r"C:\"), PathBuf::from)
}

/// Where Windows keeps a known folder. OneDrive often moves Desktop and Documents, so joining
/// the name to the profile folder is only the fallback.
fn known_folder(id: &GUID, fallback: &str) -> PathBuf {
    // SAFETY: on success the call returns a string that we copy and then free, once.
    let found = unsafe {
        SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)
            .ok()
            .and_then(|text| {
                let path = text.to_string().ok();
                CoTaskMemFree(Some(text.0.cast()));
                path
            })
    };
    found.map_or_else(|| home().join(fallback), PathBuf::from)
}

/// Turns what a person or a model writes into an absolute path: known folder names in Turkish
/// and English (also as the first part of a longer path), `~`, `%VARIABLES%`, and names without
/// any folder, which are taken to be on the desktop.
pub fn resolve_path(text: &str) -> Result<PathBuf, String> {
    let text = expand_variables(text.trim().trim_matches(['"', '\'']));
    if text.is_empty() {
        return Err("the path is empty".to_owned());
    }
    let (first, rest) = match text.find(['\\', '/']) {
        Some(at) => (&text[..at], text[at + 1..].trim_start_matches(['\\', '/'])),
        None => (text.as_str(), ""),
    };
    let named = fold_tr(first);
    let base = if first == "~" {
        Some(home())
    } else {
        FOLDERS
            .iter()
            .find(|(names, _, _)| names.contains(&named.as_str()))
            .map(|(_, id, fallback)| known_folder(id, fallback))
    };
    let path = match base {
        Some(base) if rest.is_empty() => base,
        Some(base) => base.join(rest),
        None => {
            let given = PathBuf::from(&text);
            if given.is_absolute() {
                given
            } else {
                known_folder(&FOLDERID_Desktop, "Desktop").join(given)
            }
        }
    };
    // Resolves `..` and `.`; does not need the file to exist.
    let path = std::path::absolute(&path).map_err(|error| format!("invalid path: {error}"))?;
    // A link must not lead somewhere the rules would have refused.
    Ok(match fs::canonicalize(&path) {
        Ok(real) => strip_verbatim(real),
        Err(_) => match (path.parent().map(fs::canonicalize), path.file_name()) {
            (Some(Ok(parent)), Some(name)) => strip_verbatim(parent).join(name),
            _ => path,
        },
    })
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path,
    }
}

fn expand_variables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let value = after
            .find('%')
            .filter(|end| *end > 0)
            .and_then(|end| Some((end, std::env::var(&after[..end]).ok()?)));
        rest = match value {
            Some((end, value)) => {
                out.push_str(&value);
                &after[end + 1..]
            }
            // A file name may contain the sign too.
            None => {
                out.push('%');
                after
            }
        };
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub path: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Local date and time of the last change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    #[serde(skip)]
    modified: Option<SystemTime>,
}

impl Entry {
    fn new(path: &Path, meta: Option<&fs::Metadata>) -> Self {
        let folder = meta.is_some_and(fs::Metadata::is_dir);
        let modified = meta.and_then(|meta| meta.modified().ok());
        Entry {
            path: path.to_string_lossy().into_owned(),
            folder,
            size: meta.filter(|_| !folder).map(|meta| human_size(meta.len())),
            changed: modified.map(crate::system::format_local),
            modified,
        }
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in UNITS {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What is in a folder, newest first.
pub fn list_folder(folder: &Path, limit: usize) -> Result<Listing, String> {
    let read = fs::read_dir(folder)
        .map_err(|error| format!("`{}` cannot be listed: {error}", folder.display()))?;
    let entries: Vec<Entry> = read
        .flatten()
        .map(|entry| Entry::new(&entry.path(), entry.metadata().ok().as_ref()))
        .collect();
    Ok(newest_first(entries, limit, None))
}

fn newest_first(mut entries: Vec<Entry>, limit: usize, note: Option<String>) -> Listing {
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.modified));
    let total = entries.len();
    entries.truncate(limit);
    let note = (total > limit)
        .then(|| format!("showing the {limit} most recently changed of {total}"))
        .or(note);
    Listing { entries, note }
}

/// Finds files and folders whose name contains every word of `query` in any order. Letters
/// match without regard to case and Turkish marks. `extension` narrows it down.
pub fn search(roots: &[PathBuf], query: &str, extension: Option<&str>, limit: usize) -> Listing {
    let folded = fold_tr(query);
    let words: Vec<&str> = folded.split(' ').filter(|word| !word.is_empty()).collect();
    let extension = extension.map(|ext| ext.trim_start_matches(['.', '*']).to_lowercase());
    let deadline = Instant::now() + SEARCH_TIME;
    let mut found = Vec::new();
    let mut complete = true;
    // Breadth first: what people look for is rarely buried deep.
    let mut level: Vec<PathBuf> = roots.to_vec();
    for _ in 0..SEARCH_DEPTH {
        let mut next = Vec::new();
        for folder in &level {
            if Instant::now() >= deadline {
                complete = false;
                break;
            }
            let Ok(read) = fs::read_dir(folder) else {
                continue;
            };
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                // `file_type` does not follow links, so there are no endless circles.
                let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if folder && !is_noise(&name) {
                    next.push(entry.path());
                }
                if matches_name(&name, folder, &words, extension.as_deref()) {
                    found.push(Entry::new(&entry.path(), entry.metadata().ok().as_ref()));
                }
            }
        }
        level = next;
        if !complete || level.is_empty() {
            break;
        }
    }
    let note = (!complete).then(|| {
        "the search was cut short after a few seconds; name a folder to search deeper".to_owned()
    });
    newest_first(found, limit, note)
}

fn is_noise(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_lowercase().as_str(),
            "node_modules" | "appdata" | "$recycle.bin" | "target" | "__pycache__" | "windows"
        )
}

fn matches_name(name: &str, folder: bool, words: &[&str], extension: Option<&str>) -> bool {
    if let Some(wanted) = extension {
        let actual = Path::new(name).extension().map(|ext| ext.to_string_lossy());
        if folder || !actual.is_some_and(|ext| ext.eq_ignore_ascii_case(wanted)) {
            return false;
        }
    }
    let name = fold_tr(name);
    (extension.is_some() || !words.is_empty()) && words.iter().all(|word| name.contains(word))
}

/// The folders searched when none is named.
pub fn usual_places() -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = FOLDERS
        .iter()
        .map(|(_, id, fallback)| known_folder(id, fallback))
        .collect();
    places.dedup();
    places
}

/// Reads a text file from line `from_line` (1 is the first), as much as fits.
pub fn read_text(path: &Path, from_line: usize) -> Result<String, String> {
    let fail = |error: std::io::Error| format!("`{}` cannot be read: {error}", path.display());
    let size = fs::metadata(path).map_err(fail)?.len();
    if size > 40 * 1024 * 1024 {
        return Err(format!(
            "the file is too large to read ({})",
            human_size(size)
        ));
    }
    let bytes = fs::read(path).map_err(fail)?;
    let text = decode(&bytes).ok_or_else(|| {
        format!(
            "`{}` is not a text file ({}); open it with its program instead",
            path.display(),
            human_size(size)
        )
    })?;
    let total = text.lines().count();
    let mut out = String::new();
    for (index, line) in text.lines().enumerate().skip(from_line.max(1) - 1) {
        if out.len() + line.len() > MAX_READ_BYTES {
            if out.is_empty() {
                out.extend(line.chars().take(MAX_READ_BYTES / 4));
            }
            out.push_str(&format!(
                "\n… (cut at line {} of {total}; read on with from_line)",
                index + 1
            ));
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

/// UTF-8, UTF-16 with a mark, or the Turkish Windows code page. `None` for binary content.
fn decode(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(rest).into_owned());
    }
    for (mark, to_unit) in [
        ([0xFF, 0xFE], u16::from_le_bytes as fn([u8; 2]) -> u16),
        ([0xFE, 0xFF], u16::from_be_bytes),
    ] {
        if let Some(rest) = bytes.strip_prefix(&mark) {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| to_unit([pair[0], pair[1]]))
                .collect();
            return Some(String::from_utf16_lossy(&units));
        }
    }
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(_) => Some(bytes.iter().map(|byte| from_windows_1254(*byte)).collect()),
    }
}

fn from_windows_1254(byte: u8) -> char {
    match byte {
        0xD0 => 'Ğ',
        0xDD => 'İ',
        0xDE => 'Ş',
        0xF0 => 'ğ',
        0xFD => 'ı',
        0xFE => 'ş',
        0x80 => '€',
        0x85 => '…',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x96 => '–',
        0x97 => '—',
        other => char::from(other),
    }
}

/// Writes a text file. The old content survives until the new one is complete.
pub fn write_text(path: &Path, content: &str, append: bool) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("`{}` cannot be written: {error}", path.display());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    if append {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(fail)?;
        return file.write_all(content.as_bytes()).map_err(fail);
    }
    let mut draft = path.as_os_str().to_owned();
    draft.push(".ultron-tmp");
    let draft = PathBuf::from(draft);
    fs::write(&draft, content).map_err(fail)?;
    fs::rename(&draft, path).map_err(|error| {
        let _ = fs::remove_file(&draft);
        fail(error)
    })
}

/// Moves or renames. Into an existing folder when `to` is one; never over an existing file.
pub fn move_path(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let target = free_target(from, to)?;
    if fs::rename(from, &target).is_ok() {
        return Ok(target);
    }
    // Another drive: copy, then put the original into the Recycle Bin.
    copy_tree(from, &target)?;
    recycle(from)?;
    Ok(target)
}

/// Copies a file or a folder with everything in it. Never over an existing file.
pub fn copy_path(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let target = free_target(from, to)?;
    copy_tree(from, &target)?;
    Ok(target)
}

fn free_target(from: &Path, to: &Path) -> Result<PathBuf, String> {
    if !from.exists() {
        return Err(format!("`{}` does not exist", from.display()));
    }
    let target = match from.file_name() {
        Some(name) if to.is_dir() => to.join(name),
        _ => to.to_path_buf(),
    };
    if target.exists() {
        return Err(format!(
            "`{}` already exists; choose another name",
            target.display()
        ));
    }
    if target.starts_with(from) {
        return Err("a folder cannot be put into itself".to_owned());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    Ok(target)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("`{}` cannot be copied: {error}", from.display());
    if !from.is_dir() {
        return fs::copy(from, to).map(|_| ()).map_err(fail);
    }
    fs::create_dir_all(to).map_err(fail)?;
    for entry in fs::read_dir(from).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Moves a file or folder to the Recycle Bin. Where there is none (network drives, files that
/// are too large for it) Windows itself asks the user before anything is destroyed.
pub fn recycle(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("`{}` does not exist", path.display()));
    }
    // The list of paths ends with an empty one.
    let list: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain([0, 0])
        .collect();
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(list.as_ptr()),
        fFlags: (FOF_ALLOWUNDO
            | FOF_NOCONFIRMATION
            | FOF_SILENT
            | FOF_NOERRORUI
            | FOF_WANTNUKEWARNING)
            .0 as u16,
        ..Default::default()
    };
    // SAFETY: `list` ends with two zeros and outlives the call.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 || operation.fAnyOperationsAborted.as_bool() || path.exists() {
        return Err(format!(
            "`{}` could not be moved to the Recycle Bin (is it open in a program?)",
            path.display()
        ));
    }
    Ok(())
}

/// Deletes for good. Only after the user confirmed exactly this path.
pub fn delete_for_good(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| format!("`{}` cannot be deleted: {error}", path.display()))?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|error| format!("`{}` cannot be deleted: {error}", path.display()))
}

/// Whether opening this file runs a program or script instead of showing a document.
pub fn is_program(path: &Path) -> bool {
    const PROGRAMS: &[&str] = &[
        "exe",
        "com",
        "bat",
        "cmd",
        "ps1",
        "psm1",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "msi",
        "msp",
        "msix",
        "appx",
        "scr",
        "pif",
        "cpl",
        "msc",
        "hta",
        "reg",
        "jar",
        "lnk",
        "url",
        "inf",
        "gadget",
        "application",
        "chm",
        "py",
        "pyw",
    ];
    path.extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .is_some_and(|ext| PROGRAMS.contains(&ext.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("ultron-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn knows_the_users_folders_by_their_turkish_names() {
        let desktop = resolve_path("Masaüstü").unwrap();
        assert!(desktop.is_absolute());
        assert_eq!(resolve_path("desktop").unwrap(), desktop);
        assert_eq!(
            resolve_path(r"Masaüstü\yeni klasör\a.txt").unwrap(),
            desktop.join("yeni klasör").join("a.txt")
        );
        assert_eq!(
            resolve_path("İndirilenler/x.pdf").unwrap().file_name(),
            Some("x.pdf".as_ref())
        );
        // Without a folder: on the desktop, where the user will find it.
        assert_eq!(
            resolve_path("ultron-deneme-notu.txt").unwrap(),
            desktop.join("ultron-deneme-notu.txt")
        );
        assert!(resolve_path("  ").is_err());
    }

    #[test]
    fn dots_and_variables_are_resolved() {
        assert_eq!(
            resolve_path(r"C:\a\b\..\c\.\d.txt").unwrap(),
            Path::new(r"C:\a\c\d.txt")
        );
        let temp = std::env::var("TEMP").unwrap();
        assert_eq!(expand_variables(r"%TEMP%\x"), format!(r"{temp}\x"));
        assert_eq!(expand_variables("%yok_boyle%"), "%yok_boyle%");
        assert_eq!(expand_variables("100% pamuk"), "100% pamuk");
    }

    #[test]
    fn searching_ignores_case_marks_and_word_order() {
        let folder = scratch("search");
        fs::create_dir_all(folder.join("alt/daha")).unwrap();
        fs::write(folder.join("alt/daha/Öğrenci Çalışma PLANI.pdf"), "x").unwrap();
        fs::write(folder.join("plan.txt"), "x").unwrap();
        let roots = [folder.clone()];
        let names = |query: &str, ext: Option<&str>| -> Vec<String> {
            let mut names: Vec<String> = search(&roots, query, ext, 10)
                .entries
                .iter()
                .map(|e| e.path.rsplit('\\').next().unwrap_or_default().to_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names("plani calisma", None), ["Öğrenci Çalışma PLANI.pdf"]);
        assert_eq!(names("plan", None).len(), 2);
        assert_eq!(names("", Some(".PDF")), ["Öğrenci Çalışma PLANI.pdf"]);
        assert!(names("", None).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_the_encodings_found_on_turkish_machines() {
        assert_eq!(decode("şğı".as_bytes()).as_deref(), Some("şğı"));
        assert_eq!(decode(&[0xFE, 0xF0, 0xFD, 0xDD]).as_deref(), Some("şğıİ"));
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("Ağ".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&utf16).as_deref(), Some("Ağ"));
        assert_eq!(decode(&[0x50, 0x4B, 0x03, 0x04, 0x00, 0x00]), None);
    }

    #[test]
    fn writing_moving_and_copying_never_lose_a_file() {
        let folder = scratch("write");
        let note = folder.join("yeni/not.txt");
        write_text(&note, "bir\n", false).unwrap();
        write_text(&note, "iki\n", true).unwrap();
        assert_eq!(read_text(&note, 1).unwrap(), "bir\niki\n");
        assert_eq!(read_text(&note, 2).unwrap(), "iki\n");

        let copy = copy_path(&note, &folder.join("kopya.txt")).unwrap();
        assert!(note.exists() && copy.exists());
        assert!(copy_path(&note, &copy).is_err(), "would replace a file");
        let moved = move_path(&copy, &folder.join("yeni")).unwrap();
        assert_eq!(moved, folder.join("yeni/kopya.txt"));
        assert!(move_path(&folder.join("yeni"), &folder.join("yeni/ic")).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn programs_are_told_from_documents() {
        assert!(is_program(Path::new(r"C:\x\Setup.EXE")));
        assert!(is_program(Path::new(r"C:\x\a.lnk")));
        assert!(!is_program(Path::new(r"C:\x\a.pdf")));
        assert!(!is_program(Path::new(r"C:\x\klasor")));
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(12), "12 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
