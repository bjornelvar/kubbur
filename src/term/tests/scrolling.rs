//! The scroll region, the history and the view of it.

use super::*;

const NUMBERS: &str = "1\r\n2\r\n3\r\n4\r\n5";

fn check(region: &str, cases: &[(&str, [&str; 5])]) {
    for (input, expected) in cases {
        let screen = Screen::new(5, 5, &format!("{NUMBERS}\x1b[{region}r{input}"));
        assert_eq!(screen.shown(), *expected, "{region} {input:?}");
    }
}

#[test]
fn only_the_region_scrolls() {
    check("2;4", &[
        ("\x1b[S", ["1", "3", "4", "", "5"]), ("\x1b[2S", ["1", "4", "", "", "5"]), ("\x1b[99S", ["1", "", "", "", "5"]),
        ("\x1b[T", ["1", "", "2", "3", "5"]), ("\x1b[2T", ["1", "", "", "2", "5"]), ("\x1b[65535T", ["1", "", "", "", "5"]),
        // A line feed at its end, and back at its start.
        ("\x1b[4;1H\n", ["1", "3", "4", "", "5"]), ("\x1b[4;1H\x1bD", ["1", "3", "4", "", "5"]), ("\x1b[4;1H\x1bE", ["1", "3", "4", "", "5"]),
        ("\x1b[2;1H\x1bM", ["1", "", "2", "3", "5"]),
        // Elsewhere they only move, and not off the screen.
        ("\x1b[3;1H\n", ["1", "2", "3", "4", "5"]), ("\x1b[5;1H\n\n", ["1", "2", "3", "4", "5"]), ("\x1b[1;1H\x1bM\x1bM", ["1", "2", "3", "4", "5"]),
        // Lines go in and out as far as its end.
        ("\x1b[3;1H\x1b[L", ["1", "2", "", "3", "5"]), ("\x1b[3;1H\x1b[M", ["1", "2", "4", "", "5"]), ("\x1b[3;1H\x1b[99M", ["1", "2", "", "", "5"]),
        ("\x1b[1;1H\x1b[L\x1b[M", ["1", "2", "3", "4", "5"]), ("\x1b[5;1H\x1b[L\x1b[M", ["1", "2", "3", "4", "5"]),
        // Text that is too long for its last line.
        ("\x1b[4;1Habcdefg", ["1", "3", "abcde", "fg", "5"]), ("\x1b[5;1Habcdefg", ["1", "2", "3", "4", "fgcde"]),
    ]);
}

#[test]
fn regions_that_are_none() {
    for region in ["", "0;0", "1;5", "1;99", "0", ";5", "1;65535"] {
        check(region, &[("\x1b[S", ["2", "3", "4", "5", ""])]);
    }
    // These leave the one there was, and the cursor.
    for region in ["4;2", "3;3", "5;5", "6;9", "99;100"] {
        let screen = Screen::new(5, 5, &format!("{NUMBERS}\x1b[2;4r\x1b[3;3H\x1b[{region}r\x1b[S"));
        assert_eq!(screen.shown(), ["1", "3", "4", "", "5"], "{region}");
        assert_eq!(screen.cursor(), (2, 2), "{region}");
    }
}

#[test]
fn history_comes_from_regions_at_the_top() {
    let history = |input: &str| {
        let screen = Screen::new(5, 5, &format!("{NUMBERS}{input}"));
        let size = screen.term.grid().history_size();
        (screen.rows()[..size].to_vec(), screen.shown())
    };
    assert_eq!(history("\x1b[1;3r\x1b[2S"), (vec!["1".into(), "2".into()], ["3", "", "", "4", "5"].map(String::from).to_vec()));
    assert!(history("\x1b[2;5r\x1b[2S").0.is_empty());
    assert!(history("\x1b[2;1H\x1b[M").0.is_empty());
    assert!(history("\x1b[?1049h\n\n\n\n\n\n\n").0.is_empty());
    assert!(history("\x1b[T").0.is_empty());
}

#[test]
fn the_history_keeps_the_newest() {
    let text: String = (1..=300).map(|n| format!("{n}\r\n")).collect();
    let screen = Screen::new(5, 3, &text);
    let rows = screen.rows();
    assert_eq!(screen.term.grid().history_size(), 100);
    assert_eq!((rows[0].as_str(), rows[101].as_str(), rows[102].as_str()), ("199", "300", ""));
    assert!(rows[..102].iter().zip(199..).all(|(row, n)| *row == n.to_string()));
    // With none there is none, however one looks at it.
    let mut term = Term::new(Size { columns: 5, rows: 3 }, 0, String::new());
    Processor::new().advance(&mut term, text.as_bytes());
    term.scroll_display(Scroll::Top);
    assert_eq!((term.grid().history_size(), term.grid().display_offset()), (0, 0));
}

#[test]
fn going_back_to_look() {
    let mut screen = Screen::new(5, 3, &"x\r\n".repeat(12));
    let mut after = |scroll| {
        screen.term.scroll_display(scroll);
        screen.term.grid().display_offset()
    };
    assert_eq!([after(Scroll::PageUp), after(Scroll::PageUp), after(Scroll::PageDown)], [3, 6, 3]);
    assert_eq!([after(Scroll::Top), after(Scroll::PageUp), after(Scroll::Delta(1))], [10, 10, 10]);
    assert_eq!([after(Scroll::Delta(-4)), after(Scroll::Delta(2)), after(Scroll::Delta(i32::MAX))], [6, 8, 10]);
    assert_eq!([after(Scroll::Delta(i32::MIN)), after(Scroll::PageDown), after(Scroll::Bottom)], [0, 0, 0]);
}

#[test]
fn the_view_stays_on_its_lines_when_more_comes() {
    let mut screen = Screen::new(5, 3, "a\r\nb\r\nc\r\nd\r\ne");
    screen.term.scroll_display(Scroll::Delta(1));
    let top = |screen: &Screen| screen.cell(-(screen.term.grid().display_offset() as i32), 0).c;
    assert_eq!(top(&screen), 'b');
    for more in ["\r\nf", "\r\ng\r\nh", "\x1b[S", "\x1b[2J"] {
        screen.print(more);
        assert_eq!(top(&screen), 'b', "{more:?}");
    }
    // At the bottom it goes along, and once the line is gone it is at the oldest there is.
    screen.term.scroll_display(Scroll::Bottom);
    screen.print("\r\nz");
    assert_eq!(screen.term.grid().display_offset(), 0);
    screen.term.scroll_display(Scroll::Delta(5));
    screen.print(&"\r\n".repeat(500));
    assert_eq!(screen.term.grid().display_offset(), 100);
}

#[test]
fn a_line_is_brought_into_view_by_no_more_than_it_takes() {
    let mut screen = Screen::new(5, 3, &"x\r\n".repeat(12));
    let mut offset = |line| {
        screen.term.scroll_to(Line(line));
        screen.term.grid().display_offset()
    };
    assert_eq!([offset(0), offset(2), offset(-4), offset(-3), offset(-2), offset(-1), offset(2)], [0, 0, 4, 4, 4, 3, 0]);
    assert_eq!(offset(-10), 10);
}

#[test]
fn a_selection_moves_with_its_text() {
    let after = |region: &str, input: &str| {
        let mut screen = Screen::new(5, 5, NUMBERS);
        screen.select(SelectionType::Simple, (2, 0), (2, 0));
        screen.print(&format!("\x1b[{region}r{input}"));
        screen.term.selected_text()
    };
    for (region, input) in [("", "\x1b[S"), ("", "\x1b[2S"), ("", "\x1b[3S"), ("", "\x1b[T"), ("2;4", "\x1b[S"), ("2;4", "\x1b[T"), ("4;5", "\x1b[9S"), ("2;5", "\x1b[3;1H\x1b[L"), ("", "\x1b[2;1H\x1b[M")] {
        assert_eq!(after(region, input).as_deref(), Some("3"), "{region} {input:?}");
    }
    // Its line is the one that goes.
    for (region, input) in [("2;4", "\x1b[2S"), ("2;4", "\x1b[2T"), ("", "\x1b[3;1H\x1b[M"), ("", "\x1b[3T")] {
        assert_eq!(after(region, input), None, "{region} {input:?}");
    }
}
