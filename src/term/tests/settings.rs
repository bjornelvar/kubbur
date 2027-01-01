//! Modes, titles, colours that programs set, and what they can ask for.

use super::*;

#[test]
fn modes_on_off_and_what_is_said_of_them() {
    for (mode, flag, at_first) in [
        (1, TermMode::APP_CURSOR, false), (6, TermMode::ORIGIN, false), (7, TermMode::LINE_WRAP, true), (25, TermMode::SHOW_CURSOR, true),
        (1000, TermMode::MOUSE_REPORT_CLICK, false), (1002, TermMode::MOUSE_DRAG, false), (1003, TermMode::MOUSE_MOTION, false), (1004, TermMode::FOCUS_IN_OUT, false),
        (1006, TermMode::SGR_MOUSE, false), (1007, TermMode::ALTERNATE_SCROLL, true), (1049, TermMode::ALT_SCREEN, false), (2004, TermMode::BRACKETED_PASTE, false),
    ] {
        let mut screen = Screen::new(10, 3, "");
        let mut state = |input: &str| {
            screen.print(&format!("{input}\x1b[?{mode}$p"));
            let reply = screen.replies();
            let on = screen.term.mode().contains(flag);
            assert_eq!(reply, format!("\x1b[?{mode};{}$y", if on { 1 } else { 2 }));
            on
        };
        assert_eq!(state(""), at_first, "{mode}");
        assert!(state(&format!("\x1b[?{mode}h")) && state(&format!("\x1b[?{mode}h")), "{mode}");
        assert!(!state(&format!("\x1b[?{mode}l")) && !state(&format!("\x1b[?{mode}l")), "{mode}");
        // Several at once, and all back at a reset.
        assert!(state(&format!("\x1b[?9999;{mode}h")), "{mode}");
        assert_eq!(state("\x1bc"), at_first, "{mode}");
    }
}

#[test]
fn only_one_kind_of_mouse_report() {
    let mode = |input: &str| {
        let mode = Screen::new(10, 3, input).term.mode();
        [TermMode::MOUSE_REPORT_CLICK, TermMode::MOUSE_DRAG, TermMode::MOUSE_MOTION].map(|flag| mode.contains(flag))
    };
    assert_eq!(mode("\x1b[?1000h\x1b[?1003h"), [false, false, true]);
    assert_eq!(mode("\x1b[?1003h\x1b[?1002h"), [false, true, false]);
    assert_eq!(mode("\x1b[?1000;1002;1006h"), [false, true, false]);
    // As vim ends: turns all of them off.
    assert_eq!(mode("\x1b[?1002h\x1b[?1000l"), [false, true, false]);
    assert_eq!(mode("\x1b[?1002h\x1b[?1000l\x1b[?1002l\x1b[?1003l"), [false; 3]);
}

#[test]
fn the_other_screen() {
    let mut screen = Screen::new(10, 3, "one\r\ntwo\x1b[?1049h");
    // It starts empty, with the cursor where it was.
    assert_eq!((screen.rows(), screen.cursor()), (vec![String::new(); 3], (1, 3)));
    screen.print("\x1b[H\x1b[31mfull\x1b[3;3H");
    screen.print("\x1b[?1049l!");
    assert_eq!((screen.rows(), screen.cursor()), (["one", "two!", ""].map(String::from).to_vec(), (1, 4)));
    assert_eq!(screen.cell(1, 3).fg, Color::TEXT);
    // Nothing of it is left the next time, and asking for it twice is asking once.
    screen.print("\x1b[?1049h\x1b[?1049h");
    assert_eq!(screen.rows(), ["", "", ""]);
    screen.print("x\x1b[?1049l");
    assert_eq!(screen.rows(), ["one", "two!", ""]);
    screen.print("\x1b[?1049l");
    assert_eq!(screen.rows(), ["one", "two!", ""]);
}

#[test]
fn resizing_behind_a_full_screen_program() {
    let mut screen = Screen::new(10, 3, "0123456789abc\x1b[?1049hfull");
    screen.resize(5, 4);
    screen.print("\x1b[?1049l");
    assert_eq!(screen.text().trim_end(), "0123456789abc");
    // Typing goes on behind it.
    screen.print("def");
    assert_eq!(screen.text().trim_end(), "0123456789abcdef");
}

#[test]
fn a_reset_forgets_everything() {
    let mut screen = Screen::new(10, 3, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[1;31m\x1b[4h\x1b[?6h\x1b[?7l\x1b)0\x0e\x1b[3g\x1b[5 q\x1b]0;t\x07\x1b[22t\x1b7\x1b[?1049h");
    screen.print("\x1bc");
    let new = Screen::new(10, 3, "");
    assert_eq!((screen.rows(), screen.cursor(), screen.term.mode()), (new.rows(), new.cursor(), new.term.mode()));
    assert_eq!((&screen.term.title, screen.term.cursor_style), (&None, None));
    screen.print("\x1b[23tq\t|\r\n\r\n\n");
    assert_eq!((screen.rows(), screen.term.title.clone()), (["q\t      |", "", "", ""].map(String::from).to_vec(), None));
    assert_eq!(screen.cell(-1, 0).flags, Flags::empty());
}

#[test]
fn a_reset_takes_back_the_colours() {
    let screen = Screen::new(10, 1, "\x1b]4;1;#fff\x07\x1b]10;#fff;#fff;#fff\x07\x1bc");
    assert!(screen.term.colors.iter().all(Option::is_none));
}

#[test]
fn a_132_column_switch_clears_and_forgets_the_region() {
    for input in ["\x1b[?3h", "\x1b[?3l"] {
        let screen = Screen::new(10, 3, &format!("a\r\nb\r\nc\x1b[2;3r\x1b[3;3H{input}\x1b[3;1Hx\ny"));
        assert_eq!(screen.rows(), ["", "", "x", " y"], "{input:?}");
    }
}

#[test]
fn titles() {
    let title = |input: &str| Screen::new(10, 1, input).term.title;
    for (input, expected) in [
        ("\x1b]0;a b\x07", "a b"), ("\x1b]2;a\x1b\\", "a"), ("\x1b]0;a;b;;c\x07", "a;b;;c"), ("\x1b]0;  a  \x07", "a"), ("\x1b]0;\x07", ""),
        ("\x1b]0;þ 漢 🦀\x07", "þ 漢 🦀"), ("\x1b]0;a\nb\tc\x07", "abc"), ("\x1b]0;a\x07\x1b]2;b\x07", "b"), ("\x1b]0;a\x07\x1b]1;b\x07", "a"),
    ] {
        assert_eq!(title(input).as_deref(), Some(expected), "{input:?}");
    }
    assert_eq!(title(""), None);
    // Put aside and taken back, in turn; with none left it stays.
    assert_eq!(title("\x1b]0;a\x07\x1b[22t\x1b]0;b\x07\x1b[22;0t\x1b]0;c\x07\x1b[23t").as_deref(), Some("b"));
    assert_eq!(title("\x1b]0;a\x07\x1b[22t\x1b]0;b\x07\x1b[22;0t\x1b]0;c\x07\x1b[23t\x1b[23t\x1b[23t").as_deref(), Some("a"));
    assert_eq!(title("\x1b[22t\x1b]0;b\x07\x1b[23t"), None);
    // Any number of them.
    let many = format!("\x1b]0;first\x07\x1b[22t\x1b]0;rest\x07{}{}", "\x1b[22t".repeat(5000), "\x1b[23t".repeat(5000));
    assert_eq!(title(&many).as_deref(), Some("rest"));
}

#[test]
fn a_title_too_long_is_none_at_all() {
    let screen = Screen::new(10, 1, &format!("\x1b]0;{}\x07x", "a".repeat(17 << 20)));
    assert_eq!((screen.term.title.as_deref(), screen.rows()), (None, vec!["x".to_string()]));
}

#[test]
fn colours_that_programs_set() {
    let colors = |input: &str| Screen::new(10, 1, input).term.colors;
    for (value, expected) in [
        ("#fff", Some([0xf0; 3])), ("#102030", Some([0x10, 0x20, 0x30])), ("#111222333", Some([0x11, 0x22, 0x33])), ("rgb:f/8/0", Some([255, 136, 0])),
        ("rgb:12/34/56", Some([0x12, 0x34, 0x56])), ("rgb:ffff/0000/8000", Some([255, 0, 127])), ("RGB:1/2/3", None), ("red", None), ("", None), ("#", None),
        ("#12", None), ("#12345", None), ("#gggggg", None), ("#+12+34", None), ("rgb:1/2", None), ("rgb:1/2/3/4", None), ("rgb:12345/1/1", None), ("rgb://", None),
        ("rgb:+1/1/1", None), ("#þþ", None), ("#1111222233334", None),
    ] {
        assert_eq!(colors(&format!("\x1b]4;7;{value}\x07"))[7], expected, "{value}");
    }
    // Text, background and cursor one after another from where it starts.
    let all = colors("\x1b]10;#010101;#020202;#030303;#040404\x07");
    assert_eq!(all[grid::FOREGROUND..], [Some([1; 3]), Some([2; 3]), Some([3; 3])]);
    assert_eq!(colors("\x1b]12;#010101;#020202\x07")[grid::FOREGROUND..], [None, None, Some([1; 3])]);
    // A number there is none for, and a pair without its other half.
    assert!(colors("\x1b]4;256;#fff\x07\x1b]4;-1;#fff\x07\x1b]4;;#fff\x07\x1b]4;1\x07\x1b]4;1;#fff;2\x07").iter().all(Option::is_none));
}

#[test]
fn and_take_back() {
    let set = "\x1b]4;1;#fff;2;#fff;3;#fff\x07\x1b]10;#fff;#fff;#fff\x07";
    let left = |input: &str| {
        let colors = Screen::new(10, 1, &format!("{set}{input}")).term.colors;
        (0..colors.len()).filter(|n| colors[*n].is_some()).collect::<Vec<_>>()
    };
    assert_eq!(left(""), [1, 2, 3, 256, 257, 258]);
    assert_eq!(left("\x1b]104;2\x07"), [1, 3, 256, 257, 258]);
    assert_eq!(left("\x1b]104;1;3;999;x\x07"), [2, 256, 257, 258]);
    assert_eq!((left("\x1b]104\x07"), left("\x1b]104;\x07")), (vec![256, 257, 258], vec![256, 257, 258]));
    assert_eq!((left("\x1b]110\x07"), left("\x1b]111\x07"), left("\x1b]112\x07")), (vec![1, 2, 3, 257, 258], vec![1, 2, 3, 256, 258], vec![1, 2, 3, 256, 257]));
}

#[test]
fn asking_for_colours() {
    let ask = |input: &str| {
        let events = Screen::new(10, 1, input).term.take_events();
        events.into_iter().map(|event| if let Event::Color { index, name, end } = event { (index, name, end) } else { panic!("{event:?}") }).collect::<Vec<_>>()
    };
    assert_eq!(ask("\x1b]4;1;?;200;?\x07"), [(1, "4;1".into(), "\x07"), (200, "4;200".into(), "\x07")]);
    assert_eq!(ask("\x1b]10;?;?;?;?\x1b\\"), [(256, "10".into(), "\x1b\\"), (257, "11".into(), "\x1b\\"), (258, "12".into(), "\x1b\\")]);
    assert_eq!(ask("\x1b]11;#fff;?\x07"), [(258, "12".into(), "\x07")]);
}

#[test]
fn the_clipboard() {
    let copied = |input: &str| Screen::new(10, 1, input).replies();
    for target in ["c", "", "p", "s", "cs"] {
        assert_eq!(copied(&format!("\x1b]52;{target};aGk=\x07")), "Copy(\"hi\")", "{target}");
    }
    assert_eq!(copied("\x1b]52;c;aGk\x1b\\"), "Copy(\"hi\")");
    assert_eq!(copied("\x1b]52;c;\x07"), "Copy(\"\")");
    // Another clipboard, what is not base64 or not text, and asking what is there.
    for input in ["\x1b]52;q;aGk=\x07", "\x1b]52;c;a*b\x07", "\x1b]52;c;/w==\x07", "\x1b]52;c;?\x07", "\x1b]52;c\x07", "\x1b]52\x07"] {
        assert_eq!(copied(input), "", "{input:?}");
    }
    let long = "x".repeat(300_000);
    assert_eq!(copied(&format!("\x1b]52;c;{}\x07", crate::base64::encode(long.as_bytes()))).len(), long.len() + "Copy(\"\")".len());
}

#[test]
fn answers() {
    let ask = |input: &str| Screen::new(20, 5, input).replies();
    for (question, answer) in [
        ("\x1b[c", "\x1b[?6c"), ("\x1b[0c", "\x1b[?6c"), ("\x1b[1c", ""), ("\x1bZ", "\x1b[?6c"), ("\x1b[>c", "\x1b[>0;2600;1c"), ("\x1b[=c", ""),
        ("\x1b[5n", "\x1b[0n"), ("\x1b[6n", "\x1b[1;1R"), ("\x1b[?6n", ""), ("\x1b[7n", ""), ("\x1b[3;4H\x1b[6n", "\x1b[3;4R"),
        ("\x1b[4h\x1b[4$p", "\x1b[4;1$y"), ("\x1b[20$p", "\x1b[20;0$y"), ("\x1b[?2026$p", "\x1b[?2026;2$y"), ("\x1b[?12$p", "\x1b[?12;2$y"), ("\x1b[?12h\x1b[?12$p", "\x1b[?12;1$y"),
        ("\x1b[14t", "PixelSize"), ("\x1b[18t", "\x1b[8;5;20t"), ("\x07", "Bell"),
    ] {
        assert_eq!(ask(question), answer, "{question:?}");
    }
}

#[test]
fn the_cursors_look() {
    let style = |input: &str| Screen::new(10, 1, input).term.cursor_style.map(|style| (style.shape, style.blinking));
    use CursorShape::*;
    assert_eq!((style(""), style("\x1b[0 q"), style("\x1b[ q")), (None, None, None));
    for (n, shape) in [(1, Block), (2, Block), (3, Underline), (4, Underline), (5, Beam), (6, Beam)] {
        assert_eq!(style(&format!("\x1b[{n} q")), Some((shape, n % 2 == 1)));
    }
    assert_eq!(style("\x1b[?12h"), Some((Block, true)));
    assert_eq!(style("\x1b[6 q\x1b[?12h"), Some((Beam, true)));
    assert_eq!(style("\x1b]50;CursorShape=1\x07"), Some((Beam, false)));
    assert_eq!((style("\x1b]50;CursorShape=2\x07"), style("\x1b]50;CursorShape=9\x07"), style("\x1b]50;x\x07")), (Some((Underline, false)), None, None));
}
