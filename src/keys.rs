//! Turns key presses into the bytes a terminal program expects.

use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Whether the held Option/Alt keys act as Meta (ESC prefix) under the `option_as_alt` setting.
/// Only the configured side may; the other one composes characters, as winit does for it.
/// Not every keyboard reports sides; then neither counts as held. Other systems have no composing Option.
pub fn alt_is_meta(setting: &str, mac: bool, left: bool, right: bool) -> bool {
    match setting {
        _ if !mac => true,
        "left" => left,
        "right" => right,
        // winit does not look at sides for this one, so neither may we.
        "both" => true,
        _ => false,
    }
}

/// `meta` says whether Alt should act as Meta (ESC prefix) rather than compose characters.
pub fn encode(key: &Key, text: Option<&str>, mods: ModifiersState, meta: bool, mode: TermMode) -> Option<Vec<u8>> {
    let (shift, ctrl, alt) = (mods.shift_key(), mods.control_key(), mods.alt_key());
    let modifier = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;

    let cursor = |letter: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{letter}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
    };
    let function = |letter: char| match modifier {
        1 => format!("\x1bO{letter}"),
        m => format!("\x1b[1;{m}{letter}"),
    };
    let tilde = |code: u8| match modifier {
        1 => format!("\x1b[{code}~"),
        m => format!("\x1b[{code};{m}~"),
    };

    if let Key::Named(named) = key {
        let seq = match named {
            // Word movement the way macOS terminals send it, which zsh binds by default.
            NamedKey::ArrowLeft if alt && !ctrl && !shift => "\x1bb".into(),
            NamedKey::ArrowRight if alt && !ctrl && !shift => "\x1bf".into(),
            NamedKey::ArrowUp => cursor('A'),
            NamedKey::ArrowDown => cursor('B'),
            NamedKey::ArrowRight => cursor('C'),
            NamedKey::ArrowLeft => cursor('D'),
            NamedKey::Home => cursor('H'),
            NamedKey::End => cursor('F'),
            NamedKey::Insert => tilde(2),
            // Forward kill of a word, as Option+Backspace kills backwards.
            NamedKey::Delete if alt && !ctrl && !shift => "\x1bd".into(),
            NamedKey::Delete => tilde(3),
            NamedKey::PageUp => tilde(5),
            NamedKey::PageDown => tilde(6),
            NamedKey::F1 => function('P'),
            NamedKey::F2 => function('Q'),
            NamedKey::F3 => function('R'),
            NamedKey::F4 => function('S'),
            NamedKey::F5 => tilde(15),
            NamedKey::F6 => tilde(17),
            NamedKey::F7 => tilde(18),
            NamedKey::F8 => tilde(19),
            NamedKey::F9 => tilde(20),
            NamedKey::F10 => tilde(21),
            NamedKey::F11 => tilde(23),
            NamedKey::F12 => tilde(24),
            // Shift+Enter inserts a newline in zsh and in most prompt-style TUIs.
            NamedKey::Enter if shift || alt => "\x1b\r".into(),
            NamedKey::Enter => "\r".into(),
            NamedKey::Tab if shift => "\x1b[Z".into(),
            NamedKey::Tab => "\t".into(),
            NamedKey::Backspace if alt => "\x1b\x7f".into(),
            NamedKey::Backspace if ctrl => "\x08".into(),
            NamedKey::Backspace => "\x7f".into(),
            NamedKey::Escape => "\x1b".into(),
            NamedKey::Space if ctrl => "\0".into(),
            _ => return text.filter(|t| !t.is_empty()).map(|t| t.as_bytes().to_vec()),
        };
        return Some(seq.into_bytes());
    }

    let mut out = Vec::new();
    if alt && meta {
        out.push(0x1b);
    }
    if ctrl
        && let Key::Character(c) = key
        && let Some(byte) = c.chars().next().and_then(control)
    {
        out.push(byte);
        return Some(out);
    }
    let text = match (text, key) {
        (Some(t), _) if !t.is_empty() => t,
        (_, Key::Character(c)) => c.as_str(),
        _ => return None,
    };
    out.extend_from_slice(text.as_bytes());
    Some(out)
}

fn control(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

/// Wrap pasted text so programs can tell it from typing, and so it cannot
/// smuggle in the end marker or, without bracketed paste, stray line feeds.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let clean = text.replace(['\x1b', '\x03'], "");
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(key: Key, text: Option<&str>, mods: ModifiersState, meta: bool, mode: TermMode) -> String {
        String::from_utf8(encode(&key, text, mods, meta, mode).unwrap()).unwrap()
    }

    #[test]
    fn keys() {
        let none = ModifiersState::empty();
        let normal = TermMode::empty();
        let up = || Key::Named(NamedKey::ArrowUp);
        assert_eq!(enc(up(), None, none, false, normal), "\x1b[A");
        assert_eq!(enc(up(), None, none, false, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(enc(up(), None, ModifiersState::CONTROL, false, TermMode::APP_CURSOR), "\x1b[1;5A");
        assert_eq!(enc(Key::Named(NamedKey::F5), None, ModifiersState::SHIFT, false, normal), "\x1b[15;2~");
        assert_eq!(enc(Key::Character("c".into()), Some("\x03"), ModifiersState::CONTROL, false, normal), "\x03");
        assert_eq!(enc(Key::Character("þ".into()), Some("þ"), none, false, normal), "þ");
        // Option composes characters unless it is configured as Meta.
        assert_eq!(enc(Key::Character("@".into()), Some("@"), ModifiersState::ALT, false, normal), "@");
        assert_eq!(enc(Key::Character("b".into()), Some("b"), ModifiersState::ALT, true, normal), "\x1bb");
    }

    #[test]
    fn option_delete_kills_the_word_after_the_cursor() {
        let normal = TermMode::empty();
        let del = || Key::Named(NamedKey::Delete);
        assert_eq!(enc(del(), None, ModifiersState::ALT, false, normal), "\x1bd");
        assert_eq!(enc(Key::Named(NamedKey::Backspace), None, ModifiersState::ALT, false, normal), "\x1b\x7f");
        // Plain and with other modifiers it stays the escape sequence.
        assert_eq!(enc(del(), None, ModifiersState::empty(), false, normal), "\x1b[3~");
        assert_eq!(enc(del(), None, ModifiersState::ALT | ModifiersState::SHIFT, false, normal), "\x1b[3;4~");
    }

    #[test]
    fn only_the_configured_option_is_meta() {
        // (setting, left held, right held) on the Mac.
        let meta = |setting, l, r| alt_is_meta(setting, true, l, r);
        assert!(meta("left", true, false) && !meta("left", false, true));
        assert!(meta("right", false, true) && !meta("right", true, false));
        assert!(meta("both", true, false) && meta("both", false, true) && meta("both", false, false));
        assert!(!meta("none", true, true));
        // Side unknown: composes. Elsewhere Alt is always Meta.
        assert!(!meta("left", false, false));
        assert!(alt_is_meta("none", false, false, false));
    }

    #[test]
    fn paste_cannot_escape_its_brackets() {
        assert_eq!(paste("a\x1b[201~\nrm", TermMode::BRACKETED_PASTE), b"\x1b[200~a[201~\nrm\x1b[201~");
        assert_eq!(paste("a\r\nb\n", TermMode::empty()), b"a\rb\r");
    }
}
