//! Turns key presses into the bytes a terminal program expects.

use crate::term::TermMode;
use crate::window::{Key, Mods, NamedKey};

/// Whether the held Option/Alt keys act as Meta (ESC prefix) under the `option_as_alt` setting.
/// Only the configured side may; the other one composes characters, as AppKit does for it.
/// Not every keyboard reports sides; then neither counts as held. Other systems have no composing Option.
pub fn alt_is_meta(setting: &str, mac: bool, left: bool, right: bool) -> bool {
    match setting {
        _ if !mac => true,
        "left" => left,
        "right" => right,
        // The window does not look at sides for this one, so neither may we.
        "both" => true,
        _ => false,
    }
}

/// `meta` says whether Alt should act as Meta (ESC prefix) rather than compose characters.
pub fn encode(key: &Key, text: Option<&str>, mods: Mods, meta: bool, mode: TermMode) -> Option<Vec<u8>> {
    let (shift, ctrl, alt) = (mods.shift(), mods.control(), mods.alt());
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
            NamedKey::F(1) => function('P'),
            NamedKey::F(2) => function('Q'),
            NamedKey::F(3) => function('R'),
            NamedKey::F(4) => function('S'),
            NamedKey::F(5) => tilde(15),
            NamedKey::F(6) => tilde(17),
            NamedKey::F(7) => tilde(18),
            NamedKey::F(8) => tilde(19),
            NamedKey::F(9) => tilde(20),
            NamedKey::F(10) => tilde(21),
            NamedKey::F(11) => tilde(23),
            NamedKey::F(12) => tilde(24),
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
    use crate::session::fuzz::{Rng, seeds};

    fn enc(key: Key, text: Option<&str>, mods: Mods, meta: bool, mode: TermMode) -> String {
        String::from_utf8(encode(&key, text, mods, meta, mode).unwrap()).unwrap()
    }

    #[test]
    fn keys() {
        let none = Mods::empty();
        let normal = TermMode::empty();
        let up = || Key::Named(NamedKey::ArrowUp);
        assert_eq!(enc(up(), None, none, false, normal), "\x1b[A");
        assert_eq!(enc(up(), None, none, false, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(enc(up(), None, Mods::CONTROL, false, TermMode::APP_CURSOR), "\x1b[1;5A");
        assert_eq!(enc(Key::Named(NamedKey::F(5)), None, Mods::SHIFT, false, normal), "\x1b[15;2~");
        assert_eq!(enc(Key::Character("c".into()), Some("\x03"), Mods::CONTROL, false, normal), "\x03");
        assert_eq!(enc(Key::Character("þ".into()), Some("þ"), none, false, normal), "þ");
        // Option composes characters unless it is configured as Meta.
        assert_eq!(enc(Key::Character("@".into()), Some("@"), Mods::ALT, false, normal), "@");
        assert_eq!(enc(Key::Character("b".into()), Some("b"), Mods::ALT, true, normal), "\x1bb");
    }

    #[test]
    fn option_delete_kills_the_word_after_the_cursor() {
        let normal = TermMode::empty();
        let del = || Key::Named(NamedKey::Delete);
        assert_eq!(enc(del(), None, Mods::ALT, false, normal), "\x1bd");
        assert_eq!(enc(Key::Named(NamedKey::Backspace), None, Mods::ALT, false, normal), "\x1b\x7f");
        // Plain and with other modifiers it stays the escape sequence.
        assert_eq!(enc(del(), None, Mods::empty(), false, normal), "\x1b[3~");
        assert_eq!(enc(del(), None, Mods::ALT | Mods::SHIFT, false, normal), "\x1b[3;4~");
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

    #[test]
    fn every_named_key_with_every_modifier() {
        use NamedKey::*;
        let letters = [(ArrowUp, 'A'), (ArrowDown, 'B'), (ArrowRight, 'C'), (ArrowLeft, 'D'), (Home, 'H'), (End, 'F')];
        let first = [(F(1), 'P'), (F(2), 'Q'), (F(3), 'R'), (F(4), 'S')];
        let codes = [
            (Insert, 2), (Delete, 3), (PageUp, 5), (PageDown, 6), (F(5), 15), (F(6), 17), (F(7), 18), (F(8), 19), (F(9), 20), (F(10), 21), (F(11), 23), (F(12), 24),
        ];
        for bits in 0..8 {
            let mut mods = Mods::empty();
            for (bit, flag) in [(1, Mods::SHIFT), (2, Mods::ALT), (4, Mods::CONTROL)] {
                mods.set(flag, bits & bit != 0);
            }
            // What xterm adds: 1 and the sum of Shift 1, Alt 2 and Control 4.
            let n = bits + 1;
            let press = |key, mode| enc(Key::Named(key), None, mods, false, mode);
            let words = bits == 2;
            for (key, letter) in letters {
                if words && matches!(key, ArrowLeft | ArrowRight) {
                    continue;
                }
                let (plain, app) = (press(key, TermMode::empty()), press(key, TermMode::APP_CURSOR));
                let want = if bits == 0 { [format!("\x1b[{letter}"), format!("\x1bO{letter}")] } else { [format!("\x1b[1;{n}{letter}"), format!("\x1b[1;{n}{letter}")] };
                assert_eq!([plain, app], want, "{key:?} {mods:?}");
            }
            for (key, letter) in first {
                assert_eq!(press(key, TermMode::APP_CURSOR), if bits == 0 { format!("\x1bO{letter}") } else { format!("\x1b[1;{n}{letter}") });
            }
            for (key, code) in codes {
                if words && key == Delete {
                    continue;
                }
                assert_eq!(press(key, TermMode::empty()), if bits == 0 { format!("\x1b[{code}~") } else { format!("\x1b[{code};{n}~") });
            }
        }
    }

    #[test]
    fn the_keys_that_type() {
        let (none, shift, ctrl, alt) = (Mods::empty(), Mods::SHIFT, Mods::CONTROL, Mods::ALT);
        for (key, mods, sent) in [
            (NamedKey::Enter, none, "\r"), (NamedKey::Enter, shift, "\x1b\r"), (NamedKey::Enter, alt, "\x1b\r"), (NamedKey::Enter, ctrl, "\r"),
            (NamedKey::Tab, none, "\t"), (NamedKey::Tab, shift, "\x1b[Z"), (NamedKey::Escape, none, "\x1b"),
            (NamedKey::Backspace, none, "\x7f"), (NamedKey::Backspace, ctrl, "\x08"), (NamedKey::Backspace, alt, "\x1b\x7f"), (NamedKey::Backspace, shift, "\x7f"),
            (NamedKey::Space, none, " "), (NamedKey::Space, shift, " "), (NamedKey::Space, ctrl, "\0"),
            (NamedKey::ArrowLeft, alt, "\x1bb"), (NamedKey::ArrowRight, alt, "\x1bf"), (NamedKey::ArrowLeft, alt | shift, "\x1b[1;4D"),
        ] {
            let text = if key == NamedKey::Space { Some(" ") } else { None };
            assert_eq!(enc(Key::Named(key), text, mods, false, TermMode::empty()), sent, "{key:?} {mods:?}");
        }
        // Nothing is known for this one.
        assert_eq!(encode(&Key::Named(NamedKey::F(19)), None, none, false, TermMode::empty()), None);
        assert_eq!(encode(&Key::Named(NamedKey::F(19)), Some(""), none, false, TermMode::empty()), None);
    }

    #[test]
    fn control_with_every_character() {
        let press = |c: char, mods, meta| encode(&Key::Character(c.into()), Some(&c.to_string()), mods, meta, TermMode::empty()).unwrap();
        for c in 'a'..='z' {
            let code = c as u8 & 0x1f;
            assert_eq!(press(c, Mods::CONTROL, false), [code]);
            assert_eq!(press(c.to_ascii_uppercase(), Mods::CONTROL | Mods::SHIFT, false), [code]);
            assert_eq!(press(c, Mods::CONTROL | Mods::ALT, true), [0x1b, code]);
        }
        for (c, code) in [('@', 0), ('[', 0x1b), ('\\', 0x1c), (']', 0x1d), ('^', 0x1e), ('_', 0x1f), ('/', 0x1f), ('?', 0x7f), ('2', 0), ('8', 0x7f)] {
            assert_eq!(press(c, Mods::CONTROL, false), [code], "{c}");
        }
        // Those that have none type what they are.
        for c in ['1', '9', '0', ';', ',', 'þ', 'æ'] {
            assert_eq!(press(c, Mods::CONTROL, false), c.to_string().as_bytes(), "{c}");
        }
    }

    #[test]
    fn a_paste_has_one_end_whatever_is_in_it() {
        const PARTS: &[&str] = &["a", "\n", "\r\n", "\r", "\x1b", "\x1b[201~", "[201~", "\x1b[200~", "\x03", "\x1b\x1b[201~[201~", "þ", "日本", "\t", "\x1b[2\x1b01~", "\x1b[2\x0301~"];
        for seed in 1..=seeds(500) {
            let mut rng = Rng(seed);
            let text: String = (0..rng.below(12)).map(|_| *rng.pick(PARTS)).collect();
            let sent = String::from_utf8(paste(&text, TermMode::BRACKETED_PASTE)).unwrap();
            let inner = sent.strip_prefix("\x1b[200~").and_then(|s| s.strip_suffix("\x1b[201~")).unwrap();
            assert!(!inner.contains(['\x1b', '\x03']), "seed {seed}: {sent:?}");
            // Without the brackets a line ends as Return does.
            let plain = String::from_utf8(paste(&text, TermMode::empty())).unwrap();
            assert!(!plain.contains('\n'), "seed {seed}");
            assert_eq!(plain.replace('\r', "\n"), text.replace("\r\n", "\n").replace('\r', "\n"), "seed {seed}");
        }
    }
}
