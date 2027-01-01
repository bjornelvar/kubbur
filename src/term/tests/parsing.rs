//! What is text and what is not, and what sequences that are cut, broken or unknown do: nothing.

use super::*;

/// What is left on the screen when `|` is printed after it.
fn rest(input: &str) -> String {
    let screen = Screen::new(40, 2, &format!("{input}|"));
    screen.text().trim_end().to_string()
}

#[test]
fn sequences_that_mean_nothing_here_are_not_seen() {
    for input in [
        "\x1b[5i", "\x1b[1;2;3y", "\x1b[>q", "\x1b[>0q", "\x1b[=5u", "\x1b[>1u", "\x1b[<u", "\x1b[?u", "\x1b[1;2'z", "\x1b[!p", "\x1b[?5h", "\x1b[20h", "\x1b[?9999h", "\x1b[9999h",
        "\x1b[t", "\x1b[99t", "\x1b[8;24;80t", "\x1b=", "\x1b>", "\x1bN", "\x1bO", "\x1bn", "\x1bo", "\x1b|", "\x1b}", "\x1b~", "\x1b%G", "\x1b%@", "\x1b F", "\x1b#3", "\x1b#9", "\x1b\\",
        "\x1b]1;icon\x07", "\x1b]9;4;1;50\x07", "\x1b]777;notify;a;b\x07", "\x1b]1337;File=x:AAAA\x07", "\x1b]133;Z\x07", "\x1b]\x07", "\x1b];\x07", "\x1b]abc\x07", "\x1b]0\x07",
    ] {
        assert_eq!(rest(input), "|", "{input:?}");
    }
}

#[test]
fn strings_are_not_shown_however_they_end() {
    for start in ["\x1bP", "\x1bX", "\x1b^", "\x1b_", "\x1b]", "\x1b]0;"] {
        for end in ["\x1b\\", "\x18", "\x1a", "\x1b[m", "\x1bE\x1b[H"] {
            assert_eq!(rest(&format!("{start}some [text]; þ 漢 \n\t{end}")), "|", "{start:?} {end:?}");
        }
    }
    // A bell ends only this kind.
    assert_eq!(rest("\x1b]0;a\x07"), "|");
    assert_eq!(rest("\x1bPa\x07b\x1b\\"), "|");
    // kitty's pictures and sixels are long.
    assert_eq!(rest(&format!("\x1b_Gf=100;{}\x1b\\\x1bPq{}\x1b\\", "A".repeat(100_000), "~".repeat(100_000))), "|");
}

#[test]
fn control_characters_work_inside_of_sequences() {
    // As on a real one: the carriage return happens, and then the sequence goes on.
    assert_eq!(Screen::new(10, 2, "abc\x1b[2\rC").cursor(), (0, 2));
    assert_eq!(Screen::new(10, 2, "abc\x1b[\n2D").cursor(), (1, 1));
    assert_eq!(Screen::new(10, 2, "abc\x1b\n[D").cursor(), (1, 2));
    assert_eq!(Screen::new(10, 2, "\x1b[3\x7f1mx").cell(0, 0).fg, Color::Index(1));
}

#[test]
fn a_sequence_can_be_called_off() {
    assert_eq!(rest("\x1b[31\x18m"), "m|");
    assert_eq!(rest("\x1b[31\x1am"), "m|");
    assert_eq!(rest("\x1b\x18[31m"), "[31m|");
    // Another one that starts takes its place.
    let screen = Screen::new(10, 1, "\x1b[31\x1b[1mx");
    assert_eq!((screen.cell(0, 0).fg, screen.cell(0, 0).flags), (Color::TEXT, Flags::BOLD));
    assert_eq!(Screen::new(10, 1, "\x1b]0;lost\x1b[1mx").cell(0, 0).flags, Flags::BOLD);
    assert_eq!(Screen::new(10, 1, "\x1b\x1b\x1b[1mx").cell(0, 0).flags, Flags::BOLD);
}

#[test]
fn broken_sequences_end_where_they_should() {
    for input in ["\x1b[1?m", "\x1b[?1?m", "\x1b[1<2m", "\x1b[1 2m", "\x1b[ 1m", "\x1b[??25l", "\x1b[1;>2H"] {
        assert_eq!(rest(input), "|", "{input:?}");
        let screen = Screen::new(10, 2, &format!("{input}x"));
        assert!(screen.cell(0, 0).c == 'x' && screen.cell(0, 0).flags.is_empty(), "{input:?}");
    }
}

#[test]
fn as_many_numbers_as_there_can_be() {
    let flags = |count: usize| Screen::new(5, 1, &format!("\x1b[{}1mx", "0;".repeat(count - 1))).cell(0, 0).flags;
    assert_eq!((flags(1), flags(32)), (Flags::BOLD, Flags::BOLD));
    // With more, nothing of it is done, and what comes next is not harmed.
    assert_eq!(flags(33), Flags::empty());
    assert_eq!(flags(5000), Flags::empty());
    let screen = Screen::new(5, 1, &format!("\x1b[{}m\x1b[3mx", ";".repeat(100)));
    assert_eq!(screen.cell(0, 0).flags, Flags::ITALIC);
}

#[test]
fn numbers_without_end() {
    assert_eq!(Screen::new(10, 5, &format!("\x1b[{}B", "9".repeat(100_000))).cursor(), (4, 0));
    assert_eq!(Screen::new(10, 5, &format!("\x1b[{}3B", "0".repeat(100_000))).cursor(), (3, 0));
}

#[test]
fn lines_of_bytes_that_are_no_text() {
    let screen = |bytes: &[u8]| {
        let mut screen = Screen::new(40, 1, "");
        screen.parser.advance(&mut screen.term, bytes);
        screen.rows().remove(0)
    };
    for (bytes, expected) in [
        (&b"a\xc3"[..], "a"), (b"a\xc3b", "a\u{fffd}b"), (b"\xc3\xa9", "é"), (b"\xc3\xc3\xa9", "\u{fffd}é"), (b"\xe6\xbc\xa2", "漢"),
        (b"\xe6\xbcx", "\u{fffd}x"), (b"\xf0\x9f\xa6x", "\u{fffd}x"), (b"\xfe\xff", "\u{fffd}\u{fffd}"), (b"\xc0\x80", "\u{fffd}"),
        // An escape in the middle of a character still is one.
        (b"\xe6\x1b[3Cx", "\u{fffd}   x"),
    ] {
        assert_eq!(screen(bytes).replace(' ', "."), expected.replace(' ', "."), "{bytes:x?}");
    }
}

#[test]
fn what_is_found_in_a_block_or_behind_it() {
    use super::super::parser::find;
    for length in [0, 1, 31, 32, 33, 64, 100] {
        let mut bytes = vec![b'a'; length];
        assert_eq!(find(&bytes, |b| b == 7), None);
        for at in (0..length).rev() {
            bytes[at] = 7;
            assert_eq!(find(&bytes, |b| b == 7), Some(at), "{length}");
        }
    }
}

#[test]
fn a_frame_in_every_cut() {
    // Two frames one after the other, and text around them.
    let input = b"a\x1b[?2026hb\x1b[31mc\x1b[?2026ld\x1b[?2026he\x1b[?2026lf";
    for cut in 0..input.len() {
        for second in cut..input.len() {
            let mut screen = Screen::new(10, 1, "");
            for part in [&input[..cut], &input[cut..second], &input[second..]] {
                screen.parser.advance(&mut screen.term, part);
            }
            assert_eq!(screen.rows(), ["abcdef"], "{cut} {second}");
            assert!(screen.parser.sync_deadline().is_none());
        }
    }
}

#[test]
fn a_frame_without_an_end_cannot_fill_the_memory() {
    let mut screen = Screen::new(10, 2, "\x1b[?2026h");
    let chunk = "x".repeat(64 * 1024);
    for _ in 0..40 {
        screen.print(&chunk);
    }
    // More than it may hold: it was shown, and there is no frame any more.
    assert_eq!(screen.shown(), ["xxxxxxxxxx"; 2]);
    assert!(screen.parser.sync_deadline().is_none());
}

#[test]
fn events_are_kept_up_to_a_number() {
    let mut screen = Screen::new(10, 2, &"\x07".repeat(30_000));
    assert_eq!(screen.term.take_events().len(), 20_000);
    screen.print("\x07");
    assert_eq!(screen.term.take_events(), [Event::Bell]);
    assert_eq!(screen.term.take_events(), []);
}
