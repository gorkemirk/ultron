//! Keyboard shortcut text, for example `Ctrl+Alt+Space`.
//!
//! One grammar serves the settings file, the settings window and the hotkey registration:
//! the modifiers `Ctrl`, `Alt`, `Shift`, `Win` in that order, then exactly one key, joined by
//! `+`. Parsing accepts any order and any letter case; formatting always writes the canonical
//! form. `src/lib/ipc/settings.ts` describes the same grammar for the frontend.
//!
//! Keys whose position depends on the keyboard layout (punctuation) are left out on purpose:
//! a shortcut must mean the same key on a Turkish Q and on a US keyboard.

use std::fmt;
use std::str::FromStr;

/// The key that completes a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// `A` to `Z`, stored upper-case.
    Letter(char),
    /// `0` to `9` on the main row.
    Digit(u8),
    /// `F1` to `F24`.
    Function(u8),
    Space,
    Enter,
    Tab,
    Backspace,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
}

const NAMED_KEYS: [(&str, Key); 14] = [
    ("Space", Key::Space),
    ("Enter", Key::Enter),
    ("Tab", Key::Tab),
    ("Backspace", Key::Backspace),
    ("Insert", Key::Insert),
    ("Delete", Key::Delete),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Up", Key::Up),
    ("Down", Key::Down),
    ("Left", Key::Left),
    ("Right", Key::Right),
];

impl Key {
    fn parse(token: &str) -> Option<Key> {
        if let Some((_, key)) = NAMED_KEYS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(token))
        {
            return Some(*key);
        }
        let mut chars = token.chars();
        match (chars.next(), chars.as_str()) {
            (Some(c), "") if c.is_ascii_alphabetic() => Some(Key::Letter(c.to_ascii_uppercase())),
            (Some(c), "") if c.is_ascii_digit() => Some(Key::Digit(c as u8 - b'0')),
            (Some('f' | 'F'), digits)
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                // No leading zero: `F01` is not a name anybody should have to recognise.
                match digits.parse::<u8>() {
                    Ok(n) if (1..=24).contains(&n) && !digits.starts_with('0') => {
                        Some(Key::Function(n))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Letter(c) => write!(f, "{c}"),
            Key::Digit(d) => write!(f, "{d}"),
            Key::Function(n) => write!(f, "F{n}"),
            named => {
                let name = NAMED_KEYS
                    .iter()
                    .find(|(_, key)| key == named)
                    .map_or("?", |(name, _)| name);
                f.write_str(name)
            }
        }
    }
}

/// Modifiers plus one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: Key,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChordError {
    #[error("the shortcut is empty")]
    Empty,
    #[error("`{0}` is not a key this app can use in a shortcut")]
    UnknownKey(String),
    #[error("a shortcut needs one key besides its modifiers")]
    NoKey,
    #[error("a shortcut can have only one key besides its modifiers")]
    TwoKeys,
    #[error("a shortcut needs Ctrl, Alt or Win (only F1 to F24 work on their own)")]
    NeedsModifier,
}

impl Chord {
    /// Reads a settings value: blank means "no shortcut".
    pub fn parse_setting(text: &str) -> Result<Option<Chord>, ChordError> {
        if text.trim().is_empty() {
            Ok(None)
        } else {
            text.parse().map(Some)
        }
    }
}

impl FromStr for Chord {
    type Err = ChordError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.trim().is_empty() {
            return Err(ChordError::Empty);
        }
        let (mut ctrl, mut alt, mut shift, mut win) = (false, false, false, false);
        let mut key = None;
        for token in text.split('+').map(str::trim) {
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "win" | "super" | "meta" => win = true,
                "" => return Err(ChordError::NoKey),
                _ => {
                    let parsed = Key::parse(token)
                        .ok_or_else(|| ChordError::UnknownKey(token.to_owned()))?;
                    if key.replace(parsed).is_some() {
                        return Err(ChordError::TwoKeys);
                    }
                }
            }
        }
        let key = key.ok_or(ChordError::NoKey)?;
        // Shift alone is just typing; a bare letter would swallow the key system-wide.
        if !(ctrl || alt || win || matches!(key, Key::Function(_))) {
            return Err(ChordError::NeedsModifier);
        }
        Ok(Chord {
            ctrl,
            alt,
            shift,
            win,
            key,
        })
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if held {
                write!(f, "{name}+")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    #[test]
    fn parses_the_default_shortcuts() {
        assert_eq!(
            chord("Ctrl+Alt+Space"),
            Chord {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                key: Key::Space
            }
        );
        assert_eq!(
            chord("Ctrl+Alt+Shift+Space"),
            Chord {
                ctrl: true,
                alt: true,
                shift: true,
                win: false,
                key: Key::Space
            }
        );
    }

    #[test]
    fn formatting_is_canonical_whatever_the_input_looked_like() {
        assert_eq!(chord("space + ALT+ctrl").to_string(), "Ctrl+Alt+Space");
        assert_eq!(chord("win+shift+k").to_string(), "Shift+Win+K");
        assert_eq!(chord("control+pagedown").to_string(), "Ctrl+PageDown");
        assert_eq!(chord("f13").to_string(), "F13");
        assert_eq!(chord("Alt+7").to_string(), "Alt+7");
    }

    #[test]
    fn every_key_round_trips() {
        let mut keys: Vec<Key> = NAMED_KEYS.iter().map(|(_, key)| *key).collect();
        keys.extend(('A'..='Z').map(Key::Letter));
        keys.extend((0..=9).map(Key::Digit));
        keys.extend((1..=24).map(Key::Function));
        for key in keys {
            let original = Chord {
                ctrl: true,
                alt: false,
                shift: true,
                win: false,
                key,
            };
            assert_eq!(chord(&original.to_string()), original);
        }
    }

    #[test]
    fn rejects_what_cannot_be_a_shortcut() {
        assert_eq!("".parse::<Chord>(), Err(ChordError::Empty));
        assert_eq!("  ".parse::<Chord>(), Err(ChordError::Empty));
        assert_eq!("Ctrl+Alt".parse::<Chord>(), Err(ChordError::NoKey));
        assert_eq!("Ctrl+".parse::<Chord>(), Err(ChordError::NoKey));
        assert_eq!("Ctrl+A+B".parse::<Chord>(), Err(ChordError::TwoKeys));
        assert_eq!("A".parse::<Chord>(), Err(ChordError::NeedsModifier));
        assert_eq!("Shift+A".parse::<Chord>(), Err(ChordError::NeedsModifier));
        assert_eq!(
            "Ctrl+Ş".parse::<Chord>(),
            Err(ChordError::UnknownKey("Ş".to_owned()))
        );
        assert_eq!(
            "Ctrl+F25".parse::<Chord>(),
            Err(ChordError::UnknownKey("F25".to_owned()))
        );
        assert_eq!(
            "Ctrl+F01".parse::<Chord>(),
            Err(ChordError::UnknownKey("F01".to_owned()))
        );
        assert_eq!(
            "Ctrl+Comma".parse::<Chord>(),
            Err(ChordError::UnknownKey("Comma".to_owned()))
        );
    }

    #[test]
    fn a_blank_setting_means_no_shortcut() {
        assert_eq!(Chord::parse_setting(""), Ok(None));
        assert_eq!(Chord::parse_setting("   "), Ok(None));
        assert_eq!(
            Chord::parse_setting("Ctrl+Alt+Space"),
            Ok(Some(chord("Ctrl+Alt+Space")))
        );
        assert!(Chord::parse_setting("Ctrl+Alt").is_err());
    }
}
