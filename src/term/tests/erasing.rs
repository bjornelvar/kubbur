//! Taking away what is there, and making room.

use super::*;

const LETTERS: &str = "abcde\r\nfghij\r\nklmno";

/// What is on a screen of 5 by 3 with letters after an input in the middle of it.
fn check(cases: &[(&str, [&str; 3])]) {
    for (input, expected) in cases {
        let screen = Screen::new(5, 3, &format!("{LETTERS}\x1b[2;3H{input}"));
        assert_eq!(screen.shown(), *expected, "{input:?}");
        assert_eq!(screen.cursor(), (1, 2), "{input:?}");
    }
}

#[test]
fn a_part_of_the_line() {
    check(&[
        ("\x1b[K", ["abcde", "fg", "klmno"]), ("\x1b[0K", ["abcde", "fg", "klmno"]), ("\x1b[1K", ["abcde", "   ij", "klmno"]),
        ("\x1b[2K", ["abcde", "", "klmno"]), ("\x1b[3K", ["abcde", "fghij", "klmno"]), ("\x1b[?K", ["abcde", "fghij", "klmno"]),
        ("\x1b[X", ["abcde", "fg ij", "klmno"]), ("\x1b[2X", ["abcde", "fg  j", "klmno"]), ("\x1b[0X", ["abcde", "fg ij", "klmno"]), ("\x1b[99X", ["abcde", "fg", "klmno"]),
    ]);
}

#[test]
fn a_part_of_the_screen() {
    check(&[
        ("\x1b[J", ["abcde", "fg", ""]), ("\x1b[0J", ["abcde", "fg", ""]), ("\x1b[1J", ["", "   ij", "klmno"]), ("\x1b[2J", ["", "", ""]),
        ("\x1b[3J", ["abcde", "fghij", "klmno"]), ("\x1b[4J", ["abcde", "fghij", "klmno"]),
    ]);
}

#[test]
fn characters_and_lines_move_over() {
    check(&[
        ("\x1b[P", ["abcde", "fgij", "klmno"]), ("\x1b[2P", ["abcde", "fgj", "klmno"]), ("\x1b[3P", ["abcde", "fg", "klmno"]), ("\x1b[65535P", ["abcde", "fg", "klmno"]),
        ("\x1b[@", ["abcde", "fg hi", "klmno"]), ("\x1b[2@", ["abcde", "fg  h", "klmno"]), ("\x1b[3@", ["abcde", "fg", "klmno"]), ("\x1b[65535@", ["abcde", "fg", "klmno"]),
        ("\x1b[L", ["abcde", "", "fghij"]), ("\x1b[2L", ["abcde", "", ""]), ("\x1b[99L", ["abcde", "", ""]),
        ("\x1b[M", ["abcde", "klmno", ""]), ("\x1b[2M", ["abcde", "", ""]), ("\x1b[99M", ["abcde", "", ""]),
        ("\x1b[S", ["fghij", "klmno", ""]), ("\x1b[2S", ["klmno", "", ""]), ("\x1b[T", ["", "abcde", "fghij"]), ("\x1b[99T", ["", "", ""]),
    ]);
}

#[test]
fn what_comes_in_has_the_background_and_nothing_else() {
    let style = "\x1b[1;3;4;7;9;31;44m";
    // How many cells of the whole screen are new.
    for (input, count) in [("\x1b[K", 3), ("\x1b[1K", 3), ("\x1b[2K", 5), ("\x1b[J", 8), ("\x1b[1J", 8), ("\x1b[2J", 15), ("\x1b[2X", 2), ("\x1b[2P", 2), ("\x1b[2@", 2), ("\x1b[L", 5), ("\x1b[M", 5), ("\x1b[S", 5), ("\x1b[T", 5)] {
        let screen = Screen::new(5, 3, &format!("{LETTERS}\x1b[2;3H{style}{input}"));
        let cells = (0..3).flat_map(|line| (0..5).map(move |column| (line, column))).map(|(line, column)| screen.cell(line, column));
        let new: Vec<&Cell> = cells.filter(|cell| cell.bg == Color::Index(4)).collect();
        assert_eq!(new.len(), count, "{input:?}");
        assert!(new.iter().all(|cell| **cell == Cell::blank(Color::Index(4))), "{input:?}");
    }
}

#[test]
fn behind_the_last_column_there_is_nothing_to_clear() {
    assert_eq!(Screen::new(5, 1, "abcde\x1b[K").rows(), ["abcde"]);
    assert_eq!(Screen::new(5, 1, "abcde\x1b[1K").rows(), [""]);
    assert_eq!(Screen::new(5, 1, "abcde\x1b[D\x1b[K").rows(), ["abc"]);
}

#[test]
fn clearing_the_screen_keeps_it_in_the_history() {
    let mut screen = Screen::new(5, 3, "one\r\ntwo\x1b[2J");
    assert_eq!(screen.rows(), ["one", "two", "", "", ""]);
    assert_eq!(screen.cursor(), (1, 3));
    screen.print("\x1b[3J");
    assert_eq!(screen.rows(), ["", "", ""]);
    // Not that of a full-screen program.
    screen.print("\x1b[?1049hfull\x1b[2J\x1b[?1049l");
    assert_eq!(screen.rows(), ["", "", ""]);
    // Empty lines above something stay with it.
    let screen = Screen::new(5, 3, "\r\nx\x1b[2J");
    assert_eq!(screen.rows(), ["", "x", "", "", ""]);
}

#[test]
fn clearing_ends_a_selection_only_where_it_is() {
    let kept = |input: &str| {
        let mut screen = Screen::new(5, 3, LETTERS);
        screen.select(SelectionType::Simple, (1, 1), (1, 3));
        screen.print(input);
        screen.term.selected_text()
    };
    for input in ["\x1b[1;1H\x1b[K", "\x1b[3;1H\x1b[2K", "\x1b[3;1H\x1b[J", "\x1b[1;5H\x1b[1J", "\x1b[3J"] {
        assert_eq!(kept(input).as_deref(), Some("ghi"), "{input:?}");
    }
    for input in ["\x1b[2;1H\x1b[K", "\x1b[2;1H\x1b[1K", "\x1b[1;1H\x1b[J", "\x1b[3;1H\x1b[1J", "\x1b[2J", "\x1bc", "\x1b[?1049h"] {
        assert_eq!(kept(input), None, "{input:?}");
    }
}

#[test]
fn a_screen_of_e_and_a_reset() {
    let mut screen = Screen::new(3, 2, "\x1b[41m\x1b#8");
    assert_eq!(screen.rows(), ["EEE", "EEE"]);
    assert_eq!(screen.cell(1, 2).bg, Color::GROUND);
    screen.print("\x1bc");
    assert_eq!(screen.rows(), ["", ""]);
}
