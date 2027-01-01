//! Colours and looks.

use super::*;

/// The cell that `x` makes after some styles.
fn styled(styles: &str) -> Cell {
    Screen::new(5, 1, &format!("{styles}x")).cell(0, 0).clone()
}

#[test]
fn each_look_on_and_off() {
    for (on, flag, offs) in [
        ("1", Flags::BOLD, &["22", "21", "0", ""][..]), ("2", Flags::DIM, &["22", "0"]), ("3", Flags::ITALIC, &["23", "0"]),
        ("4", Flags::UNDERLINE, &["24", "4:0", "0"]), ("4:1", Flags::UNDERLINE, &["24"]), ("4:3", Flags::UNDERLINE, &["24", "4:0"]), ("4:5", Flags::UNDERLINE, &["24"]),
        ("7", Flags::INVERSE, &["27", "0"]), ("8", Flags::HIDDEN, &["28", "0"]), ("9", Flags::STRIKEOUT, &["29", "0"]),
    ] {
        assert_eq!(styled(&format!("\x1b[{on}m")).flags, flag, "{on}");
        for off in offs {
            // What it does not name stays.
            let cell = styled(&format!("\x1b[1;2;3;4;7;8;9m\x1b[{off}m"));
            assert!(!cell.flags.intersects(flag), "{off}");
            assert_eq!(cell.flags.is_empty(), matches!(*off, "0" | ""), "{off}");
        }
    }
    assert_eq!(styled("\x1b[1;3m\x1b[4m").flags, Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE);
}

#[test]
fn the_sixteen_colours() {
    for n in 0..8u16 {
        assert_eq!(styled(&format!("\x1b[{}m", 30 + n)).fg, Color::Index(n));
        assert_eq!(styled(&format!("\x1b[{}m", 90 + n)).fg, Color::Index(8 + n));
        assert_eq!(styled(&format!("\x1b[{}m", 40 + n)).bg, Color::Index(n));
        assert_eq!(styled(&format!("\x1b[{}m", 100 + n)).bg, Color::Index(8 + n));
    }
    let cell = styled("\x1b[31;42m\x1b[39m");
    assert_eq!((cell.fg, cell.bg), (Color::TEXT, Color::Index(2)));
    let cell = styled("\x1b[31;42m\x1b[49m");
    assert_eq!((cell.fg, cell.bg), (Color::Index(1), Color::GROUND));
    assert_eq!(styled("\x1b[31;42;1m\x1b[m"), Cell { c: 'x', ..Cell::default() });
}

#[test]
fn more_colours() {
    for n in [0u16, 15, 16, 128, 255] {
        for form in [format!("5;{n}"), format!("5:{n}")] {
            let join = if form.contains(':') { ':' } else { ';' };
            assert_eq!(styled(&format!("\x1b[38{join}{form}m")).fg, Color::Index(n));
            assert_eq!(styled(&format!("\x1b[48{join}{form}m")).bg, Color::Index(n));
        }
    }
    let rgb = Color::Rgb([0, 128, 255]);
    let cell = styled("\x1b[38;2;0;128;255;48:2::0:128:255;58:2::0:128:255m");
    assert_eq!((cell.fg, cell.bg, cell.underline()), (rgb, rgb, Some(rgb)));
    // What comes behind a colour counts.
    let cell = styled("\x1b[1;38;5;9;3;48;2;1;2;3;4m");
    assert_eq!((cell.fg, cell.bg, cell.flags), (Color::Index(9), Color::Rgb([1, 2, 3]), Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE));
    // The line's own colour goes by itself.
    assert_eq!(styled("\x1b[4;58;5;3m\x1b[59m").underline(), None);
    assert_eq!(styled("\x1b[4;58;5;3m\x1b[24m").underline(), Some(Color::Index(3)));
}

#[test]
fn colours_that_are_none() {
    for styles in ["38", "38;5", "38;2;1;2", "38;5;256", "38;2;256;0;0", "38:5", "38:2:1:2", "38:5:256", "38:9:1", "38:"] {
        assert_eq!(styled(&format!("\x1b[{styles}m")).fg, Color::TEXT, "{styles}");
    }
    for styles in ["10", "20", "50", "65535", "99999", "200", "5", "53"] {
        assert_eq!(styled(&format!("\x1b[1;{styles};3m")).flags, Flags::BOLD | Flags::ITALIC, "{styles}");
    }
}

#[test]
fn what_only_looks_like_styles() {
    // Of these xterm sets how keys are sent, and the others mean nothing here.
    for input in ["\x1b[>4;1m", "\x1b[?1m", "\x1b[>1m", "\x1b[=1m", "\x1b[1$m", "\x1b[1 m", "\x1b[1!m"] {
        assert_eq!(styled(input), Cell { c: 'x', ..Cell::default() }, "{input:?}");
    }
}

#[test]
fn a_style_covers_what_is_printed_under_it() {
    let screen = Screen::new(10, 2, "a\x1b[31mb漢\x1b[0mc\x1b[44m\x1b[K");
    let fg: Vec<Color> = (0..5).map(|c| screen.cell(0, c).fg).collect();
    assert_eq!(fg, [Color::TEXT, Color::Index(1), Color::Index(1), Color::Index(1), Color::TEXT]);
    assert!((5..10).all(|c| screen.cell(0, c).bg == Color::Index(4)) && screen.cell(0, 4).bg == Color::GROUND);
    // It goes on over line ends, and to the other screen and back.
    let screen = Screen::new(10, 2, "\x1b[31ma\r\nb\x1b[?1049hc");
    assert_eq!(screen.cell(1, 1).fg, Color::Index(1));
    let screen = Screen::new(10, 2, "\x1b[31m\x1b[?1049h\x1b[32mb\x1b[?1049lc");
    assert_eq!(screen.cell(0, 0).fg, Color::Index(1));
}

#[test]
fn links() {
    let screen = Screen::new(20, 2, "a\x1b]8;;https://a.is/?q=1;2\x07bc\x1b[31md\x1b[0me\x1b]8;;\x07f\x1b]8;id=7:x=y;http://b.is\x1b\\g\x1b]8;;http://c.is\x07h");
    let links: Vec<Option<&str>> = (0..8).map(|c| screen.cell(0, c).link()).collect();
    let a = Some("https://a.is/?q=1;2");
    assert_eq!(links, [None, a, a, a, a, None, Some("http://b.is"), Some("http://c.is")]);
    // Blank cells are not part of it, nor is what has no address.
    assert_eq!(Screen::new(5, 1, "\x1b]8;;http://a\x07\x1b[2X\x1b[K").cell(0, 0).link(), None);
    for input in ["\x1b]8\x07x", "\x1b]8;\x07x", "\x1b]8;http://a\x07x"] {
        assert_eq!(Screen::new(5, 1, input).cell(0, 0).link(), None, "{input:?}");
    }
    // A reset ends it.
    assert_eq!(Screen::new(5, 1, "\x1b]8;;http://a\x07\x1bcx").cell(0, 0).link(), None);
}

#[test]
fn cells_without_extras_have_none_allocated() {
    let screen = Screen::new(10, 1, "\x1b[4;58;5;1ma\x1b[59mb\x1b]8;;http://a\x07c\x1b]8;;\x07d");
    let extra: Vec<bool> = (0..5).map(|c| screen.cell(0, c).extra.is_some()).collect();
    assert_eq!(extra, [true, false, true, false, false]);
}

#[test]
fn so_many_numbers_and_no_more() {
    let flags = |numbers: usize| Screen::new(5, 1, &format!("\x1b[{}1mx", "1;".repeat(numbers - 1))).cell(0, 0).flags;
    assert_eq!((flags(32), flags(33), flags(500)), (Flags::BOLD, Flags::empty(), Flags::empty()));
}
