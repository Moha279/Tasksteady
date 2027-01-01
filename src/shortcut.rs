//! The keys that open quick add from any app.

use std::fmt;

/// Shift, with either Ctrl or Alt, and one more key.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Keys {
    /// Alt instead of Ctrl.
    pub alt: bool,
    /// As Windows numbers it. A letter has the same number on every keyboard layout.
    pub key: u8,
}

/// What is held down at one moment.
pub struct Pressed {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
    pub key: Option<u8>,
}

const SPACE: u8 = 0x20;
const F1: u8 = 0x70;
/// Windows keeps F12 for debuggers.
const F11: u8 = 0x7a;

pub fn usable(key: u8) -> bool {
    key.is_ascii_uppercase() || key == SPACE || (F1..=F11).contains(&key)
}

impl Keys {
    pub const DEFAULT: Keys = Keys { alt: false, key: SPACE };

    /// Or why these keys cannot be used.
    pub fn from_pressed(p: &Pressed) -> Result<Keys, &'static str> {
        if p.win {
            return Err("Windows keeps its own key for itself. Use Ctrl or Alt, with Shift.");
        }
        if p.ctrl && p.alt {
            return Err("Ctrl and Alt together types special characters on many keyboards. Use only one of them.");
        }
        if !p.shift || !(p.ctrl || p.alt) {
            return Err("Hold Shift and Ctrl, or Shift and Alt, so typing and copying keep working.");
        }
        let key = p.key.filter(|key| usable(*key)).ok_or("Use a letter from A to Z, Space, or F1 to F11.")?;
        Ok(Keys { alt: p.alt, key })
    }

    /// Reads what `to_string` wrote.
    pub fn parse(text: &str) -> Option<Keys> {
        let all = (0..=u8::MAX).filter(|key| usable(*key)).flat_map(|key| [false, true].map(|alt| Keys { alt, key }));
        all.into_iter().find(|keys| keys.to_string() == text)
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(if self.alt { "Alt+Shift+" } else { "Ctrl+Shift+" })?;
        match self.key {
            SPACE => f.write_str("Space"),
            key @ F1..=F11 => write!(f, "F{}", key - F1 + 1),
            key => write!(f, "{}", key as char),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(held: &str, key: Option<u8>) -> Pressed {
        Pressed { shift: held.contains('S'), ctrl: held.contains('C'), alt: held.contains('A'), win: held.contains('W'), key }
    }

    #[test]
    fn every_allowed_combination_survives_writing_and_reading() {
        let usable = (b'A'..=b'Z').chain([0x20]).chain(0x70..=0x7a);
        let all: Vec<Keys> =
            usable.flat_map(|key| ["CS", "AS"].map(|held| Keys::from_pressed(&pressed(held, Some(key))).unwrap())).collect();
        assert_eq!(all.len(), 2 * 38);
        for keys in &all {
            assert_eq!(Keys::parse(&keys.to_string()), Some(*keys));
        }
        assert_eq!(Keys::DEFAULT.to_string(), "Ctrl+Shift+Space");
        assert_eq!(Keys { alt: true, key: 0x76 }.to_string(), "Alt+Shift+F7");
    }

    #[test]
    fn refused_combinations_say_why() {
        let why = |held, key| Keys::from_pressed(&pressed(held, key)).unwrap_err();
        let a = Some(b'A');
        assert_eq!(why("WCS", a), "Windows keeps its own key for itself. Use Ctrl or Alt, with Shift.");
        assert_eq!(why("CAS", a), "Ctrl and Alt together types special characters on many keyboards. Use only one of them.");
        for held in ["C", "S", "A", ""] {
            assert_eq!(why(held, a), "Hold Shift and Ctrl, or Shift and Alt, so typing and copying keep working.");
        }
        for key in [None, Some(0x7b), Some(b'5')] {
            assert_eq!(why("CS", key), "Use a letter from A to Z, Space, or F1 to F11.");
        }
    }

    #[test]
    fn unreadable_text_is_no_shortcut() {
        for text in ["", "Space", "Ctrl+Space", "Ctrl+Alt+Shift+A", "Ctrl+Shift+F12", "Ctrl+Shift+\u{c4}", "Ctrl+Shift+", "ctrl+shift+a "] {
            assert_eq!(Keys::parse(text), None, "{text}");
        }
    }
}
