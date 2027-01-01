//! Another size: no text may be lost, and typing goes on where it was.

use super::*;
use crate::session::fuzz::{Rng, seeds};
use crate::tab::{MIN_COLUMNS, MIN_ROWS};

/// Lines as a program might print them: short, long, empty, with wide characters and marks.
fn lines(rng: &mut Rng, count: usize) -> Vec<String> {
    const PARTS: &[&str] = &["a", "bc", "hello", " ", "漢", "字漢字", "e\u{301}", "🦀", "x-y-z", "0123456789", "þ", "漢\u{300}"];
    let line = |rng: &mut Rng| {
        let parts = [0, 1, 4, 30][rng.below(4)];
        let text: String = (0..parts).map(|_| *rng.pick(PARTS)).collect();
        // Spaces at the end of a line are the one thing a terminal does not know of.
        text.trim_end().to_string()
    };
    (0..count).map(|_| line(rng)).collect()
}

#[test]
fn no_text_is_lost_whatever_the_sizes() {
    for seed in 0..seeds(150) {
        let mut rng = Rng(seed * 77 + 5);
        let count = 1 + rng.below(12);
        // Something at the end, as a prompt is.
        let text = lines(&mut rng, count).join("\n") + "\n$";
        // No window gets smaller than this.
        let size = |rng: &mut Rng| (MIN_COLUMNS + rng.below(30), MIN_ROWS + rng.below(12));
        let (columns, rows) = size(&mut rng);
        let mut term = Term::new(Size { columns, rows }, 10_000, SEPARATORS.into());
        let mut parser = Processor::new();
        parser.advance(&mut term, text.replace('\n', "\r\n").as_bytes());
        let mut screen = Screen { term, parser };
        let mut typed = text;
        assert_eq!(screen.text().trim_end(), typed, "seed {seed} at {columns} by {rows}");
        for step in 0..8 {
            let (columns, rows) = size(&mut rng);
            screen.resize(columns, rows);
            assert_eq!(screen.text().trim_end(), typed, "seed {seed}, step {step}: to {columns} by {rows}");
            let cursor = screen.cursor();
            assert!(cursor.0 < rows as i32 && cursor.1 < columns, "seed {seed}");
            // Typing goes on at the end of the text.
            screen.print("+");
            typed.push('+');
            assert_eq!(screen.text().trim_end(), typed, "seed {seed}, step {step}: typed at {columns} by {rows}");
        }
    }
}

#[test]
fn the_cursor_stays_on_its_character() {
    for seed in 0..seeds(300) {
        let mut rng = Rng(seed * 53 + 11);
        // No character is there twice.
        let mut next = 0xff;
        let mut line = |rng: &mut Rng| {
            let length = [1, 5, 20, 70][rng.below(4)];
            // Every fifth or so is wide.
            (0..length).map(|_| { next += 1; char::from_u32(if rng.below(5) == 0 { 0x4e00 + next } else { next }).unwrap() }).filter(|c| crate::term::width(*c).is_some_and(|width| width > 0)).collect::<String>()
        };
        let text = (0..1 + rng.below(10)).map(|_| line(&mut rng)).collect::<Vec<_>>().join("\r\n");
        let size = |rng: &mut Rng| (MIN_COLUMNS + rng.below(30), MIN_ROWS + rng.below(12));
        let (columns, rows) = size(&mut rng);
        let mut screen = Screen::new(columns, rows, &text);
        let mut all = screen.text().trim_end().to_string();
        let (line, column) = (rng.below(rows) as i32, rng.below(columns));
        let on = screen.cell(line, column).c;
        if on == ' ' {
            continue;
        }
        screen.print(&format!("\x1b[{};{}H", line + 1, column + 1));
        for step in 0..6 {
            let (columns, rows) = size(&mut rng);
            screen.resize(columns, rows);
            let at = screen.cursor();
            // With more than a screenful below it, its line is above the screen and it cannot follow.
            let above = (screen.term.topmost_line().0..0).any(|line| screen.term.grid()[Line(line)].cells().iter().any(|cell| cell.c == on));
            if at.0 == 0 && above {
                break;
            }
            assert_eq!(screen.cell(at.0, at.1).c, on, "seed {seed}, step {step}: at {at:?} in {columns} by {rows}");
            // When it gets too small, only what is below the cursor goes.
            let left = screen.text().trim_end().to_string();
            assert!(all.starts_with(&left) && left.contains(on), "seed {seed}, step {step}: at {at:?} in {columns} by {rows}\n{left}\n{all}");
            all = left;
        }
    }
}

#[test]
fn the_colours_and_tags_go_along() {
    let mut screen = Screen::new(20, 4, "");
    screen.term.set_tag(Some((3, 1)));
    screen.print("\x1b[31mred\x1b[32mgreen\x1b[0m\x1b]8;;http://a\x07link\x1b]8;;\x07");
    let looks = |screen: &Screen| {
        let cells = (screen.term.topmost_line().0..=screen.term.bottommost_line().0).flat_map(|line| screen.term.grid()[Line(line)].cells().to_vec());
        cells.filter(|cell| cell.c != ' ').map(|cell| (cell.c, cell.fg, cell.tag(), cell.link().map(String::from))).collect::<Vec<_>>()
    };
    let before = looks(&screen);
    assert_eq!(before.len(), 12);
    for columns in [3, 7, 2, 50, 12] {
        screen.resize(columns, 4);
        assert_eq!(looks(&screen), before, "{columns}");
    }
}

#[test]
fn fewer_and_more_rows() {
    let mut screen = Screen::new(5, 5, "1\r\n2\r\n3");
    // Empty ones below the cursor go first.
    screen.resize(5, 3);
    assert_eq!((screen.rows(), screen.cursor()), (["1", "2", "3"].map(String::from).to_vec(), (2, 1)));
    // Then those on top move out of sight, and come back.
    screen.resize(5, 2);
    assert_eq!((screen.term.grid().history_size(), screen.shown(), screen.cursor()), (1, ["2", "3"].map(String::from).to_vec(), (1, 1)));
    screen.resize(5, 4);
    assert_eq!((screen.rows(), screen.cursor()), (["1", "2", "3", ""].map(String::from).to_vec(), (2, 1)));
}

#[test]
fn the_region_is_the_whole_screen_again() {
    let mut screen = Screen::new(5, 4, "\x1b[2;3r");
    screen.resize(5, 3);
    screen.print("\x1b[H1\r\n2\r\n3\r\n4");
    assert_eq!(screen.rows(), ["1", "2", "3", "4"]);
}

#[test]
fn a_cursor_behind_the_last_column_stays_behind_its_text() {
    for columns in [3, 4, 5, 6, 9, 10, 11, 30] {
        let mut screen = Screen::new(10, 3, "0123456789");
        screen.resize(columns, 3);
        screen.print("x");
        assert_eq!(screen.text().trim_end(), "0123456789x", "{columns}");
    }
}

#[test]
fn a_cursor_far_behind_the_text_keeps_its_distance() {
    // As a program leaves it that has moved there and not printed yet.
    let mut screen = Screen::new(20, 3, "ab\x1b[15G");
    screen.resize(10, 3);
    screen.print("x");
    assert_eq!(screen.text().trim_end(), format!("ab{}x", " ".repeat(12)));
}

#[test]
fn the_view_stays_within_the_history() {
    for seed in 0..seeds(60) {
        let mut rng = Rng(seed * 31 + 7);
        let text = lines(&mut rng, 40).join("\r\n");
        let mut screen = Screen::new(12, 4, &text);
        for _ in 0..10 {
            screen.term.scroll_display([Scroll::Top, Scroll::PageUp, Scroll::Delta(3), Scroll::Bottom][rng.below(4)]);
            screen.resize(2 + rng.below(30), 1 + rng.below(10));
            let grid = screen.term.grid();
            assert!(grid.display_offset() <= grid.history_size() && grid.history_size() <= 100, "seed {seed}");
        }
    }
}

#[test]
fn nothing_is_smaller_than_two_by_one() {
    let mut screen = Screen::new(10, 5, "漢字 abc");
    screen.resize(0, 0);
    assert_eq!((screen.term.columns(), screen.term.screen_lines()), (2, 1));
    screen.resize(20, 3);
    assert_eq!(screen.text().trim_end(), "漢字 abc");
}
