//! `settings.json` in the data directory.
//!
//! Loading never fails: the app has to start with whatever is on disk. Saving replaces the
//! file in one step, so a crash or a power cut cannot leave half a file behind.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ultron_core::Settings;

pub const FILE_NAME: &str = "settings.json";
/// Where an unreadable settings file is kept, so the user's edits are not simply lost.
pub const BAD_FILE_NAME: &str = "settings.bad.json";

/// Where the settings that `load` returned came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Read from the file.
    File,
    /// There is no file yet: first start.
    Defaults,
    /// The file could not be read or understood. It was set aside as `settings.bad.json`
    /// (when that was possible) and the defaults are in use.
    Recovered,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("could not write {}: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("could not encode the settings: {0}")]
    Encode(#[from] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// The store for `settings.json` inside `dir` (the data directory).
    pub fn in_dir(dir: impl AsRef<Path>) -> Self {
        SettingsStore {
            path: dir.as_ref().join(FILE_NAME),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the settings, already sanitized.
    pub fn load(&self) -> (Settings, Origin) {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return (Settings::default(), Origin::Defaults);
            }
            Err(error) => {
                tracing::warn!(path = %self.path.display(), %error, "settings file is unreadable; using defaults");
                self.set_aside();
                return (Settings::default(), Origin::Recovered);
            }
        };
        // A UTF-8 byte order mark is what Notepad adds when somebody edits the file by hand.
        match serde_json::from_str::<Settings>(text.trim_start_matches('\u{feff}')) {
            Ok(settings) => (settings.sanitized(), Origin::File),
            Err(error) => {
                tracing::warn!(path = %self.path.display(), %error, "settings file is not valid; using defaults");
                self.set_aside();
                (Settings::default(), Origin::Recovered)
            }
        }
    }

    /// Writes the settings (sanitized first) and returns what was written.
    pub fn save(&self, settings: &Settings) -> Result<Settings, SettingsError> {
        let settings = settings.clone().sanitized();
        let mut json = serde_json::to_vec_pretty(&settings)?;
        json.push(b'\n');

        let write_error = |source| SettingsError::Write {
            path: self.path.clone(),
            source,
        };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(write_error)?;
        }
        // Write next to the target and rename over it: on NTFS the rename replaces the old
        // file in one step, so readers see either the old settings or the new ones.
        let temporary = self.path.with_extension("json.tmp");
        let result = (|| {
            let mut file = File::create(&temporary)?;
            file.write_all(&json)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.path)
        })();
        if let Err(source) = result {
            let _ = fs::remove_file(&temporary);
            return Err(write_error(source));
        }
        Ok(settings)
    }

    fn set_aside(&self) {
        let bad = self.path.with_file_name(BAD_FILE_NAME);
        if let Err(error) = fs::rename(&self.path, &bad) {
            tracing::warn!(%error, "could not set the broken settings file aside");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use ultron_core::settings::{FullscreenBehavior, Language};

    use super::*;

    /// A directory of its own for one test, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "ultron-store-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn first_start_uses_defaults_and_writes_nothing() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        assert_eq!(store.load(), (Settings::default(), Origin::Defaults));
        assert!(!store.path().exists());
    }

    #[test]
    fn what_was_saved_is_loaded_again() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        let mut settings = Settings::default();
        settings.general.language = Language::En;
        settings.overlay.monitor = Some(r"\\.\DISPLAY2".to_owned());
        settings.overlay.fullscreen = FullscreenBehavior::Show;
        settings.overlay.reduce_motion = true;
        settings.hotkeys.talk = "Alt+F9".to_owned();
        settings.hotkeys.panel = String::new();

        assert_eq!(store.save(&settings).unwrap(), settings);
        assert_eq!(store.load(), (settings, Origin::File));
        assert!(!store.path().with_extension("json.tmp").exists());
    }

    #[test]
    fn saving_creates_the_directory() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(dir.0.join("not").join("there").join("yet"));
        store.save(&Settings::default()).unwrap();
        assert_eq!(store.load().1, Origin::File);
    }

    #[test]
    fn saving_sanitizes() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        let mut settings = Settings::default();
        settings.hotkeys.talk = "space+ctrl+alt".to_owned();
        settings.hotkeys.panel = "nonsense".to_owned();
        let saved = store.save(&settings).unwrap();
        assert_eq!(saved.hotkeys.talk, "Ctrl+Alt+Space");
        assert_eq!(saved.hotkeys.panel, "Ctrl+Alt+Shift+Space");
        assert_eq!(store.load().0, saved);
    }

    #[test]
    fn a_broken_file_is_set_aside_and_defaults_are_used() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        fs::write(store.path(), "{ this is not json").unwrap();

        assert_eq!(store.load(), (Settings::default(), Origin::Recovered));
        assert!(!store.path().exists());
        assert_eq!(
            fs::read_to_string(dir.0.join(BAD_FILE_NAME)).unwrap(),
            "{ this is not json"
        );
        // The next start is an ordinary first start.
        assert_eq!(store.load().1, Origin::Defaults);
    }

    #[test]
    fn a_wrong_type_counts_as_broken() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        fs::write(store.path(), r#"{ "general": { "language": 7 } }"#).unwrap();
        assert_eq!(store.load().1, Origin::Recovered);
    }

    #[test]
    fn a_hand_edited_file_is_sanitized_on_load() {
        let dir = TempDir::new();
        let store = SettingsStore::in_dir(&dir.0);
        // Notepad's byte order mark, a missing section and a sloppy shortcut.
        fs::write(
            store.path(),
            "\u{feff}{ \"hotkeys\": { \"talk\": \"alt+ctrl+j\" } }",
        )
        .unwrap();
        let (settings, origin) = store.load();
        assert_eq!(origin, Origin::File);
        assert_eq!(settings.hotkeys.talk, "Ctrl+Alt+J");
        assert_eq!(settings.hotkeys.panel, "Ctrl+Alt+Shift+Space");
        assert_eq!(settings.general.language, Language::System);
    }
}
