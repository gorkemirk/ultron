//! Places Ultron never reads or writes, and places where a change is a change to Windows.
//!
//! The rules work on text, after the path was made absolute, and refuse whatever is not a plain
//! absolute path instead of guessing at it.

use std::sync::OnceLock;

/// What a tool wants to do with a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// What the rules say about a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Ordinary,
    /// Windows itself or installed programs: only with the user's explicit confirmation.
    System,
    /// Never, whatever anybody confirms.
    Forbidden(&'static str),
}

/// The folders of this user that the rules are written in terms of.
#[derive(Debug, Clone)]
pub struct Rules {
    forbidden: Vec<(String, &'static str)>,
    system: Vec<String>,
}

const CREDENTIALS: &str = "it holds another program's sign-in data";
const BROWSER_SECRETS: &str = "it holds a browser's saved passwords and cookies";
const OWN_SECRETS: &str = "it holds Ultron's own keys and settings";

impl Rules {
    /// `variable` looks up an environment variable; `own_data` is Ultron's data folder.
    fn new(variable: impl Fn(&str) -> Option<String>, own_data: &str) -> Self {
        let folder = |name: &str| variable(name).unwrap_or_default();
        let home = folder("USERPROFILE");
        let local = folder("LOCALAPPDATA");
        let roaming = folder("APPDATA");
        let forbidden = [
            (format!(r"{home}\.claude"), CREDENTIALS),
            (format!(r"{home}\.claude.json"), CREDENTIALS),
            (format!(r"{home}\.codex"), CREDENTIALS),
            (format!(r"{home}\.gemini"), CREDENTIALS),
            (format!(r"{home}\.antigravity"), CREDENTIALS),
            (format!(r"{home}\.ssh"), CREDENTIALS),
            (format!(r"{home}\.gnupg"), CREDENTIALS),
            (format!(r"{home}\.aws"), CREDENTIALS),
            (format!(r"{home}\.azure"), CREDENTIALS),
            (format!(r"{home}\.git-credentials"), CREDENTIALS),
            (format!(r"{home}\.npmrc"), CREDENTIALS),
            (format!(r"{local}\Microsoft\Credentials"), CREDENTIALS),
            (format!(r"{local}\Microsoft\Vault"), CREDENTIALS),
            (format!(r"{roaming}\Microsoft\Credentials"), CREDENTIALS),
            (format!(r"{roaming}\Microsoft\Protect"), CREDENTIALS),
            (format!(r"{roaming}\Microsoft\Vault"), CREDENTIALS),
            (format!(r"{roaming}\gcloud"), CREDENTIALS),
            (format!(r"{local}\Google\Chrome\User Data"), BROWSER_SECRETS),
            (
                format!(r"{local}\Microsoft\Edge\User Data"),
                BROWSER_SECRETS,
            ),
            (format!(r"{local}\BraveSoftware"), BROWSER_SECRETS),
            (
                format!(r"{roaming}\Mozilla\Firefox\Profiles"),
                BROWSER_SECRETS,
            ),
            (format!(r"{roaming}\Opera Software"), BROWSER_SECRETS),
            (own_data.to_owned(), OWN_SECRETS),
        ]
        .into_iter()
        .filter_map(|(path, why)| Some((normalise(&path)?, why)))
        .collect();

        let system = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
        ]
        .into_iter()
        .filter_map(|name| normalise(&variable(name)?))
        .collect();
        Rules { forbidden, system }
    }

    pub fn judge(&self, path: &str, access: Access) -> Place {
        let Some(path) = normalise(path) else {
            return Place::Forbidden("it is not a plain path on a drive");
        };
        if let Some((_, why)) = self
            .forbidden
            .iter()
            .find(|(root, _)| is_inside(&path, root))
        {
            return Place::Forbidden(why);
        }
        // Deleting or moving a folder takes what is inside along.
        if access == Access::Write
            && let Some((_, why)) = self
                .forbidden
                .iter()
                .find(|(inner, _)| is_inside(inner, &path))
        {
            return Place::Forbidden(why);
        }
        let touches_system = self
            .system
            .iter()
            .any(|root| is_inside(&path, root) || is_inside(root, &path));
        if access == Access::Write && (touches_system || is_drive_root(&path)) {
            return Place::System;
        }
        Place::Ordinary
    }

    /// Whether a script mentions a forbidden place, in whatever way it spells it.
    pub fn mentioned_in(&self, script: &str) -> Option<&'static str> {
        const GIVEAWAYS: &[(&str, &str)] = &[
            (".credentials.json", CREDENTIALS),
            (".codex", CREDENTIALS),
            (".claude\\", CREDENTIALS),
            ("\\.ssh", CREDENTIALS),
            (".git-credentials", CREDENTIALS),
            ("microsoft\\credentials", CREDENTIALS),
            ("microsoft\\protect", CREDENTIALS),
            ("microsoft\\vault", CREDENTIALS),
            ("cmdkey", CREDENTIALS),
            ("vaultcmd", CREDENTIALS),
            ("passwordvault", CREDENTIALS),
            ("credread", CREDENTIALS),
            ("protecteddata", CREDENTIALS),
            ("login data", BROWSER_SECRETS),
            ("logins.json", BROWSER_SECRETS),
            ("key4.db", BROWSER_SECRETS),
            ("cookies.sqlite", BROWSER_SECRETS),
            ("network\\cookies", BROWSER_SECRETS),
        ];
        // The usual ways to break up a word in PowerShell.
        let text: String = script
            .to_lowercase()
            .replace('/', "\\")
            .chars()
            .filter(|c| !matches!(c, '`' | '^' | '"' | '\'' | '+'))
            .collect();
        GIVEAWAYS
            .iter()
            .find(|(part, _)| text.contains(part))
            .map(|(_, why)| *why)
            .or_else(|| {
                self.forbidden
                    .iter()
                    .find(|(path, _)| text.contains(path.as_str()))
                    .map(|(_, why)| *why)
            })
    }
}

/// The rules for the user this process runs as.
pub fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        Rules::new(
            |name| std::env::var(name).ok().filter(|value| !value.is_empty()),
            &ultron_core::paths::data_dir().to_string_lossy(),
        )
    })
}

/// Lower-case absolute drive path with `\` and no trailing separator, or `None`.
fn normalise(path: &str) -> Option<String> {
    let text = path.trim().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let mut symbols = text.chars();
    let drive = symbols.next().filter(char::is_ascii_alphabetic)?;
    if symbols.next() != Some(':') || symbols.next() != Some('\\') {
        return None;
    }
    let mut normal = format!("{}:", drive.to_ascii_lowercase());
    for part in text[3..].split('\\').filter(|part| !part.is_empty()) {
        // Windows ignores trailing dots and spaces, so `.ssh.` is `.ssh`. A `..` that is still
        // here, a stream name or a short name means the path is not what it looks like.
        let part = part.trim_end_matches(['.', ' ']);
        if part.is_empty() || part.contains(':') || is_short_name(part) {
            return None;
        }
        normal.push('\\');
        normal.push_str(&part.to_lowercase());
    }
    Some(normal)
}

/// `CLAUDE~1`: another name for a folder that the rules know by its long one.
fn is_short_name(part: &str) -> bool {
    part.split('.').next().is_some_and(|stem| {
        stem.rsplit_once('~').is_some_and(|(name, digits)| {
            !name.is_empty() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        })
    }) && part.len() <= 12
}

fn is_drive_root(normal: &str) -> bool {
    normal.len() == 2
}

/// Whether `path` is `root` or lies below it. Both are normalised.
fn is_inside(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Rules {
        Rules::new(
            |name| {
                Some(
                    match name {
                        "USERPROFILE" => r"C:\Users\ayse",
                        "LOCALAPPDATA" => r"C:\Users\ayse\AppData\Local",
                        "APPDATA" => r"C:\Users\ayse\AppData\Roaming",
                        "SystemRoot" => r"C:\Windows",
                        "ProgramFiles" => r"C:\Program Files",
                        "ProgramFiles(x86)" => r"C:\Program Files (x86)",
                        "ProgramData" => r"C:\ProgramData",
                        _ => return None,
                    }
                    .to_owned(),
                )
            },
            r"C:\Users\ayse\AppData\Local\Ultron",
        )
    }

    fn forbidden(path: &str, access: Access) -> bool {
        matches!(example().judge(path, access), Place::Forbidden(_))
    }

    #[test]
    fn sign_in_data_is_out_of_reach_however_it_is_spelled() {
        for path in [
            r"C:\Users\ayse\.claude\.credentials.json",
            r"c:/users/AYSE/.codex/auth.json",
            r"C:\Users\ayse\.ssh.\id_ed25519",
            r"\\?\C:\Users\ayse\.ssh\id_ed25519",
            r"C:\Users\ayse\CLAUDE~1\x",
            r"C:\Users\ayse\AppData\Local\Google\Chrome\User Data\Default\Login Data",
            r"C:\Users\ayse\AppData\Local\Ultron\secrets.dat",
        ] {
            assert!(forbidden(path, Access::Read), "{path}");
        }
        assert!(!forbidden(
            r"C:\Users\ayse\.claude-notes\a.txt",
            Access::Read
        ));
    }

    #[test]
    fn a_folder_that_contains_sign_in_data_can_be_read_but_not_taken_away() {
        assert_eq!(
            example().judge(r"C:\Users\ayse", Access::Read),
            Place::Ordinary
        );
        assert!(forbidden(r"C:\Users\ayse", Access::Write));
        assert!(forbidden(r"C:\Users\ayse\AppData", Access::Write));
        assert_eq!(
            example().judge(r"C:\Users\ayse\Desktop\a.txt", Access::Write),
            Place::Ordinary
        );
    }

    #[test]
    fn changing_windows_or_programs_is_a_system_change() {
        for path in [
            r"C:\Windows\System32\drivers\etc\hosts",
            r"C:\Program Files\App\app.ini",
            r"D:\",
        ] {
            assert_eq!(
                example().judge(path, Access::Write),
                Place::System,
                "{path}"
            );
            assert_eq!(
                example().judge(path, Access::Read),
                Place::Ordinary,
                "{path}"
            );
        }
    }

    #[test]
    fn whatever_is_not_a_plain_path_is_refused() {
        for path in [
            "notlar.txt",
            r"C:\Users\ayse\..\bora\x",
            r"\\.\PhysicalDrive0",
            r"C:\Users\ayse\a.txt:stream",
            r"\\server\share\x",
            "",
        ] {
            assert!(forbidden(path, Access::Read), "{path}");
        }
    }

    #[test]
    fn scripts_cannot_mention_forbidden_places() {
        let rules = example();
        for script in [
            r"Get-Content $HOME\.claude\.credentials.json",
            r"type ~/.codex/auth.json",
            r"gc ('.creden'+'tials.json')",
            "cmdkey /list",
            r"Copy-Item 'C:\Users\Ayse\AppData\Local\Ultron\settings.json' D:\",
        ] {
            assert!(rules.mentioned_in(script).is_some(), "{script}");
        }
        assert_eq!(
            rules.mentioned_in(r"Get-ChildItem C:\Users\ayse\Desktop"),
            None
        );
    }
}
