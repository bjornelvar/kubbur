//! What is particular to the terminal. `session/fuzz.rs` tries everything else on it.

use super::grid::Color;
use super::parser::Processor;
use super::select::Side;
use super::*;

mod erasing;
mod model;
mod moving;
mod parsing;
mod printing;
mod resizing;
mod scrolling;
mod selecting;
mod settings;
mod styles;

struct Screen {
    term: Term,
    parser: Processor,
}

impl Screen {
    fn new(columns: usize, rows: usize, input: &str) -> Self {
        let term = Term::new(Size { columns, rows }, 100, SEPARATORS.into());
        let mut screen = Self { term, parser: Processor::new() };
        screen.print(input);
        screen
    }

    fn print(&mut self, input: &str) {
        self.parser.advance(&mut self.term, input.as_bytes());
    }

    fn resize(&mut self, columns: usize, rows: usize) {
        self.term.resize(Size { columns, rows });
    }

    /// Every row there is, the history too, without the spaces at the end.
    fn rows(&self) -> Vec<String> {
        let row = |l| self.term.grid()[Line(l)].cells().iter().map(|cell| cell.c).collect::<String>().trim_end().to_string();
        (self.term.topmost_line().0..=self.term.bottommost_line().0).map(row).collect()
    }

    /// Those of them that are on the screen.
    fn shown(&self) -> Vec<String> {
        self.rows().split_off(self.term.grid().history_size())
    }

    fn cell(&self, line: i32, column: usize) -> &Cell {
        &self.term.grid()[Line(line)][Column(column)]
    }

    /// All there is as it would be copied.
    fn text(&self) -> String {
        self.term.text(Point::new(self.term.topmost_line(), Column(0)), Point::new(self.term.bottommost_line(), self.term.last_column()))
    }

    fn cursor(&self) -> (i32, usize) {
        let point = self.term.grid().cursor.point;
        (point.line.0, point.column.0)
    }

    fn replies(&mut self) -> String {
        let events = self.term.take_events().into_iter();
        events.map(|event| if let Event::Reply(text) = event { text } else { format!("{event:?}") }).collect()
    }

    fn select(&mut self, kind: SelectionType, from: (i32, usize), to: (i32, usize)) -> Option<String> {
        let point = |(line, column)| Point::new(Line(line), Column(column));
        let mut selection = Selection::new(kind, point(from), Side::Left);
        selection.update(point(to), Side::Right);
        self.term.selection = Some(selection);
        self.term.selected_text()
    }
}

#[test]
fn text_is_the_same_however_it_is_cut() {
    let input = "a\x1b[31mb\u{1b}]0;tæ\x07þ漢🎉e\u{301}\x1b[1;4:3;38:2::1:2:3mx\x1b[?1049h\x1b[?1049ly\u{fffd}".as_bytes();
    let whole = Screen::new(20, 3, std::str::from_utf8(input).unwrap());
    for cut in 0..input.len() {
        let mut parts = Screen::new(20, 3, "");
        parts.parser.advance(&mut parts.term, &input[..cut]);
        parts.parser.advance(&mut parts.term, &input[cut..]);
        assert_eq!(parts.term.grid()[Line(0)].cells(), whole.term.grid()[Line(0)].cells(), "cut at {cut}");
        assert_eq!(parts.term.title.as_deref(), Some("tæ"));
    }
}

#[test]
fn broken_characters_become_marks() {
    let mut screen = Screen::new(20, 1, "");
    screen.parser.advance(&mut screen.term, b"a\xe6\x97b\xffc\xed\xa0\x80d\x9be\xf0\x9f");
    screen.parser.advance(&mut screen.term, b"f");
    assert_eq!(screen.rows(), ["a\u{fffd}b\u{fffd}c\u{fffd}\u{fffd}de\u{fffd}f"]);
}

#[test]
fn lines_are_split_and_joined_when_the_width_changes() {
    let mut screen = Screen::new(10, 4, "0123456789abcdef\r\nshort\r\n> ");
    assert_eq!(screen.rows(), ["0123456789", "abcdef", "short", ">"]);
    screen.resize(5, 4);
    assert_eq!(screen.rows(), ["01234", "56789", "abcde", "f", "short", ">"]);
    assert_eq!(screen.cursor(), (3, 2));
    screen.resize(20, 4);
    assert_eq!(screen.rows(), ["0123456789abcdef", "short", ">", ""]);
    assert_eq!(screen.cursor(), (2, 2));
    // A wide character is not cut in two.
    let mut screen = Screen::new(6, 3, "abc漢字");
    assert_eq!(screen.rows(), ["abc漢 ", "字", ""].map(str::trim_end));
    screen.resize(4, 3);
    assert_eq!(screen.rows(), ["abc", "漢 字", ""]);
    screen.resize(8, 3);
    assert_eq!(screen.term.text(Point::default(), Point::new(Line(0), Column(7))), "abc漢字");
}

#[test]
fn the_alternate_screen_is_not_joined_and_leaves_the_other_as_it_was() {
    let mut screen = Screen::new(10, 2, "one\r\ntwo\x1b[?1049h\x1b[Hfull screen");
    screen.resize(5, 2);
    assert_eq!(screen.rows(), ["full", "n"]);
    screen.print("\x1b[?1049l");
    assert_eq!(screen.rows(), ["one", "two"]);
    assert_eq!(screen.cursor(), (1, 3));
}

// The rows had cells with a background in front and without behind, and looked blank to `Row::clear`.
#[test]
fn a_coloured_row_that_has_grown_is_cleared_whole() {
    let mut screen = Screen::new(6, 3, "\x1b[46m\x1b[2J\x1b[m");
    screen.resize(16, 3);
    screen.print("\x1b[H\x1b[J");
    assert!((0..3).all(|line| screen.term.grid()[Line(line)].is_empty()));
}

#[test]
fn half_a_wide_character_never_stays() {
    for input in ["漢\x1b[G\x1b[P", "漢\x1b[2Gx", "漢\x1b[Gx", "a漢\x1b[3G\x1b[K", "a漢\x1b[2G\x1b[1K", "漢\x1b[2G\x1b[@", "ab漢\x1b[G\x1b[@", "漢\x1b[2G\x1b[X", "ab漢\x1b[G\x1b[4hx"] {
        let screen = Screen::new(4, 2, input);
        let flags = |c| screen.term.grid()[Line(0)][Column(c)].flags;
        assert!((0..4).all(|c| !flags(c).intersects(Flags::WIDE)), "{input:?}");
    }
}

#[test]
fn deleting_more_than_there_is_leaves_what_is_before_the_cursor() {
    let screen = Screen::new(10, 1, "abcdefgh\x1b[4G\x1b[99P");
    assert_eq!(screen.rows(), ["abc"]);
}

#[test]
fn clearing_up_to_the_cursor_takes_the_first_line_too() {
    let screen = Screen::new(10, 3, "one\r\ntwo\r\nthree\x1b[2;2H\x1b[1J");
    assert_eq!(screen.rows(), ["", "  o", "three"]);
}

#[test]
fn moving_inside_a_scroll_region_counts_from_the_cursor() {
    let mut screen = Screen::new(10, 8, "\x1b[3;6r\x1b[?6h\x1b[2;2H");
    assert_eq!(screen.cursor(), (3, 1));
    screen.print("\x1b[B");
    assert_eq!(screen.cursor(), (4, 1));
    screen.print("\x1b[5G\x1b[9A");
    assert_eq!(screen.cursor(), (2, 4));
}

#[test]
fn only_what_leaves_the_top_of_the_screen_is_history() {
    let mut screen = Screen::new(10, 3, "1\r\n2\r\n3\r\n4");
    assert_eq!(screen.rows(), ["1", "2", "3", "4"]);
    screen.print("\x1b[2;3r\x1b[3;1H\n\n");
    assert_eq!(screen.rows(), ["1", "2", "", ""]);
    // Clearing an empty screen puts no empty lines there.
    screen.print("\x1bc\x1b[2J\x1b[2J");
    assert_eq!(screen.rows(), ["", "", ""]);
}

#[test]
fn questions_are_answered() {
    let ask = |question| Screen::new(20, 5, question).replies();
    assert_eq!(ask("ab\x1b[6n\x1b[5n\x1b[c"), "\x1b[1;3R\x1b[0n\x1b[?6c");
    assert_eq!(ask("\x1b[?25$p\x1b[?1004$p\x1b[?9999$p\x1b[4$p"), "\x1b[?25;1$y\x1b[?1004;2$y\x1b[?9999;0$y\x1b[4;2$y");
    assert_eq!(ask("\x1b[18t"), "\x1b[8;5;20t");
    assert_eq!(ask("\x1b]11;?\x07"), r#"Color { index: 257, name: "11", end: "\u{7}" }"#);
    assert_eq!(ask("\x1b]52;c;w74=\x1b\\\x1b]52;c;?\x07"), r#"Copy("þ")"#);
}

#[test]
fn colours_in_every_notation() {
    let color = |input| {
        let screen = Screen::new(5, 1, input);
        let cell = &screen.term.grid()[Line(0)][Column(0)];
        (cell.fg, cell.underline())
    };
    let red = Color::Rgb([1, 2, 3]);
    for input in ["\x1b[38;2;1;2;3mx", "\x1b[38:2:1:2:3mx", "\x1b[38:2::1:2:3mx"] {
        assert_eq!(color(input), (red, None), "{input:?}");
    }
    assert_eq!(color("\x1b[38;5;9;58:5:4mx"), (Color::Index(9), Some(Color::Index(4))));
    assert_eq!(color("\x1b[91;58;5;4m\x1b[0mx"), (Color::TEXT, None));
    let set = Screen::new(5, 1, "\x1b]4;1;#123;2;rgb:ff/0/8080\x07\x1b]12;#111122223333\x07").term.colors;
    assert_eq!([set[1], set[2], set[grid::CURSOR]], [Some([0x10, 0x20, 0x30]), Some([255, 0, 0x80]), Some([0x11, 0x22, 0x33])]);
}

#[test]
fn a_frame_shows_whole() {
    let mut screen = Screen::new(10, 1, "old\x1b[?2026h\r\x1b[Knew\x1b[?20");
    assert_eq!(screen.rows(), ["old"]);
    assert!(screen.parser.sync_deadline().is_some());
    screen.print("26l!");
    assert_eq!(screen.rows(), ["new!"]);
    assert!(screen.parser.sync_deadline().is_none());
    // One that never ends is shown when its time is up.
    screen.print("\x1b[?2026h?");
    assert_eq!(screen.rows(), ["new!"]);
    let Screen { term, parser } = &mut screen;
    parser.stop_sync(term);
    assert_eq!(screen.rows(), ["new!?"]);
}

#[test]
fn selecting_takes_what_was_meant() {
    use SelectionType::*;
    let mut screen = Screen::new(12, 5, "let x = (a, [b]);\r\n漢字 a\tb\r\nend");
    assert_eq!(screen.select(Simple, (0, 4), (0, 6)).unwrap(), "x =");
    assert_eq!(screen.select(Semantic, (0, 1), (0, 1)).unwrap(), "let");
    // From one bracket to its other half, in the next row.
    assert_eq!(screen.select(Semantic, (0, 8), (0, 8)).unwrap(), "(a, [b])");
    assert_eq!(screen.select(Lines, (1, 0), (1, 0)).unwrap(), "let x = (a, [b]);\n");
    assert_eq!(screen.select(Simple, (2, 1), (2, 11)).unwrap(), "漢字 a\tb\n".trim_end());
    assert_eq!(screen.select(Semantic, (2, 3), (2, 3)).unwrap(), "漢字");
    // It stays on its text when that scrolls, and goes when the text does.
    assert_eq!(screen.select(Simple, (3, 0), (3, 2)).unwrap(), "end");
    screen.print("\r\n\r\n\r\n");
    assert_eq!(screen.term.selected_text().unwrap(), "end");
    screen.print("\x1b[2J\x1b[3J");
    assert_eq!(screen.term.selected_text(), None);
}
