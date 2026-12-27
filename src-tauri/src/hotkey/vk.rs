//! From a chord in the settings grammar to what Windows registers: modifier bits and a
//! virtual-key code. Pure; the numbers are checked against the `windows` crate in the tests.

use ultron_core::hotkey::{Chord, Key};

/// `MOD_*` bits of `RegisterHotKey`.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

/// Virtual-key codes of the modifier keys, for asking whether they are still held.
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
/// Alt.
const VK_MENU: u32 = 0x12;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;

/// A chord as Windows wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Registration {
    /// `MOD_*` bits, without `MOD_NOREPEAT` (the registration adds it).
    pub modifiers: u32,
    /// Virtual-key code of the key that completes the chord.
    pub vk: u32,
}

/// `None` for a key that cannot be registered. Chords that come out of the settings parser
/// always can; the check is for values built by hand.
pub fn registration(chord: &Chord) -> Option<Registration> {
    let mut modifiers = 0;
    for (held, bit) in [
        (chord.ctrl, MOD_CONTROL),
        (chord.alt, MOD_ALT),
        (chord.shift, MOD_SHIFT),
        (chord.win, MOD_WIN),
    ] {
        if held {
            modifiers |= bit;
        }
    }
    Some(Registration {
        modifiers,
        vk: virtual_key(chord.key)?,
    })
}

/// The virtual-key code of a key. These do not depend on the keyboard layout, which is why the
/// chord grammar has only these keys.
pub fn virtual_key(key: Key) -> Option<u32> {
    Some(match key {
        // 'A'..'Z' and '0'..'9' are their own virtual-key codes.
        Key::Letter(letter) if letter.is_ascii_uppercase() => letter as u32,
        Key::Digit(digit) if digit <= 9 => 0x30 + u32::from(digit),
        Key::Function(number) if (1..=24).contains(&number) => 0x70 + u32::from(number) - 1,
        Key::Letter(_) | Key::Digit(_) | Key::Function(_) => return None,
        Key::Backspace => 0x08,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Space => 0x20,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
    })
}

/// Whether the whole chord is still held: its key and every modifier it names. `down` says
/// whether the key with a virtual-key code is down right now.
///
/// Letting go of any part ends a hold, which is what "hold to talk" means to the user; the key
/// alone would keep "talking" while it already types into the app in front.
pub fn is_held(registration: Registration, down: impl Fn(u32) -> bool) -> bool {
    let needs = |bit: u32| registration.modifiers & bit != 0;
    down(registration.vk)
        && (!needs(MOD_CONTROL) || down(VK_CONTROL))
        && (!needs(MOD_ALT) || down(VK_MENU))
        && (!needs(MOD_SHIFT) || down(VK_SHIFT))
        && (!needs(MOD_WIN) || down(VK_LWIN) || down(VK_RWIN))
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::KeyboardAndMouse as win;

    use super::*;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    fn vk(text: &str) -> u32 {
        registration(&chord(text)).unwrap().vk
    }

    #[test]
    fn modifier_bits_are_the_ones_windows_defines() {
        assert_eq!(MOD_ALT, win::MOD_ALT.0);
        assert_eq!(MOD_CONTROL, win::MOD_CONTROL.0);
        assert_eq!(MOD_SHIFT, win::MOD_SHIFT.0);
        assert_eq!(MOD_WIN, win::MOD_WIN.0);
        assert_eq!(VK_SHIFT, u32::from(win::VK_SHIFT.0));
        assert_eq!(VK_CONTROL, u32::from(win::VK_CONTROL.0));
        assert_eq!(VK_MENU, u32::from(win::VK_MENU.0));
        assert_eq!(VK_LWIN, u32::from(win::VK_LWIN.0));
        assert_eq!(VK_RWIN, u32::from(win::VK_RWIN.0));
    }

    #[test]
    fn the_default_shortcuts_map_to_what_windows_expects() {
        assert_eq!(
            registration(&chord("Ctrl+Alt+Space")),
            Some(Registration {
                modifiers: MOD_CONTROL | MOD_ALT,
                vk: u32::from(win::VK_SPACE.0),
            })
        );
        assert_eq!(
            registration(&chord("Ctrl+Alt+Shift+Space")),
            Some(Registration {
                modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT,
                vk: u32::from(win::VK_SPACE.0),
            })
        );
        assert_eq!(
            registration(&chord("Shift+Win+K")).map(|r| r.modifiers),
            Some(MOD_SHIFT | MOD_WIN)
        );
        assert_eq!(registration(&chord("F13")).map(|r| r.modifiers), Some(0));
    }

    #[test]
    fn named_keys_have_their_windows_codes() {
        let expected = [
            ("Space", win::VK_SPACE),
            ("Enter", win::VK_RETURN),
            ("Tab", win::VK_TAB),
            ("Backspace", win::VK_BACK),
            ("Insert", win::VK_INSERT),
            ("Delete", win::VK_DELETE),
            ("Home", win::VK_HOME),
            ("End", win::VK_END),
            ("PageUp", win::VK_PRIOR),
            ("PageDown", win::VK_NEXT),
            ("Up", win::VK_UP),
            ("Down", win::VK_DOWN),
            ("Left", win::VK_LEFT),
            ("Right", win::VK_RIGHT),
        ];
        for (name, code) in expected {
            assert_eq!(vk(&format!("Ctrl+{name}")), u32::from(code.0), "{name}");
        }
    }

    #[test]
    fn letters_digits_and_function_keys_cover_their_ranges() {
        assert_eq!(vk("Ctrl+A"), u32::from(win::VK_A.0));
        assert_eq!(vk("Ctrl+z"), u32::from(win::VK_Z.0));
        assert_eq!(vk("Ctrl+0"), u32::from(win::VK_0.0));
        assert_eq!(vk("Ctrl+9"), u32::from(win::VK_9.0));
        assert_eq!(vk("F1"), u32::from(win::VK_F1.0));
        assert_eq!(vk("F12"), u32::from(win::VK_F12.0));
        assert_eq!(vk("F24"), u32::from(win::VK_F24.0));
        for (offset, letter) in ('A'..='Z').enumerate() {
            assert_eq!(virtual_key(Key::Letter(letter)), Some(0x41 + offset as u32));
        }
    }

    #[test]
    fn every_key_of_the_grammar_has_a_distinct_code() {
        let mut keys: Vec<Key> = vec![
            Key::Space,
            Key::Enter,
            Key::Tab,
            Key::Backspace,
            Key::Insert,
            Key::Delete,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
            Key::Up,
            Key::Down,
            Key::Left,
            Key::Right,
        ];
        keys.extend(('A'..='Z').map(Key::Letter));
        keys.extend((0..=9).map(Key::Digit));
        keys.extend((1..=24).map(Key::Function));
        let mut codes: Vec<u32> = keys
            .iter()
            .map(|key| virtual_key(*key).unwrap_or_else(|| panic!("{key:?} has no code")))
            .collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), keys.len());
    }

    #[test]
    fn keys_built_by_hand_outside_the_grammar_are_refused() {
        for key in [
            Key::Letter('a'),
            Key::Letter('Ş'),
            Key::Letter('1'),
            Key::Digit(10),
            Key::Function(0),
            Key::Function(25),
        ] {
            assert_eq!(virtual_key(key), None, "{key:?}");
            let chord = Chord {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
                key,
            };
            assert_eq!(registration(&chord), None);
        }
    }

    #[test]
    fn a_chord_is_held_while_its_key_and_all_its_modifiers_are_down() {
        let talk = registration(&chord("Ctrl+Alt+Space")).unwrap();
        let space = u32::from(win::VK_SPACE.0);
        let held = |keys: &[u32]| {
            let keys = keys.to_vec();
            is_held(talk, move |vk| keys.contains(&vk))
        };
        assert!(held(&[space, VK_CONTROL, VK_MENU]));
        // More keys than needed do not matter.
        assert!(held(&[space, VK_CONTROL, VK_MENU, VK_SHIFT]));
        assert!(!held(&[VK_CONTROL, VK_MENU]));
        assert!(!held(&[space, VK_MENU]));
        assert!(!held(&[space, VK_CONTROL]));
        assert!(!held(&[]));
    }

    #[test]
    fn either_windows_key_holds_a_win_chord() {
        let chord = registration(&chord("Win+F9")).unwrap();
        let f9 = u32::from(win::VK_F9.0);
        assert!(is_held(chord, |vk| vk == f9 || vk == VK_LWIN));
        assert!(is_held(chord, |vk| vk == f9 || vk == VK_RWIN));
        assert!(!is_held(chord, |vk| vk == f9));
    }

    #[test]
    fn a_bare_function_key_is_held_by_itself() {
        let chord = registration(&chord("F13")).unwrap();
        let f13 = u32::from(win::VK_F13.0);
        assert!(is_held(chord, |vk| vk == f13));
        assert!(!is_held(chord, |_| false));
    }
}
