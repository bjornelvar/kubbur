//! What the mouse takes.

use super::*;
use SelectionType::*;

fn point((line, column): (i32, usize)) -> Point {
    Point::new(Line(line), Column(column))
}

/// From half of a cell to half of another.
fn sides(screen: &mut Screen, from: ((i32, usize), Side), to: ((i32, usize), Side)) -> Option<String> {
    let mut selection = Selection::new(Simple, point(from.0), from.1);
    selection.update(point(to.0), to.1);
    screen.term.selection = Some(selection);
    screen.term.selected_text()
}

#[test]
fn a_cell_counts_from_its_middle() {
    use Side::*;
    let mut screen = Screen::new(10, 2, "abcdef");
    for (from, to, expected) in [
        ((1, Left), (3, Right), Some("bcd")), ((1, Right), (3, Right), Some("cd")), ((1, Left), (3, Left), Some("bc")), ((1, Right), (3, Left), Some("c")),
        ((1, Left), (1, Right), Some("b")), ((1, Left), (1, Left), None), ((1, Right), (2, Left), None), ((1, Right), (2, Right), Some("c")), ((1, Left), (2, Left), Some("b")),
    ] {
        let at = |(column, side): (usize, Side)| ((0, column), side);
        assert_eq!(sides(&mut screen, at(from), at(to)).as_deref(), expected, "{from:?} {to:?}");
        // The same from the other end.
        assert_eq!(sides(&mut screen, at(to), at(from)).as_deref(), expected, "{to:?} {from:?}");
    }
}

#[test]
fn over_several_lines() {
    let mut screen = Screen::new(6, 4, "one\r\ntwo 2\r\n\r\nend");
    assert_eq!(screen.select(Simple, (0, 1), (1, 2)).unwrap(), "ne\ntwo");
    assert_eq!(screen.select(Simple, (1, 4), (3, 0)).unwrap(), "2\n\ne");
    assert_eq!(screen.select(Simple, (0, 5), (1, 0)).unwrap(), "\nt");
    // To the end of a line takes its line break along only when something of the next one is.
    assert_eq!(screen.select(Simple, (0, 0), (0, 5)).unwrap(), "one");
    assert_eq!(sides(&mut screen, ((0, 0), Side::Left), ((1, 0), Side::Left)).unwrap(), "one");
}

#[test]
fn all_of_it_is_all_the_text() {
    let mut screen = Screen::new(7, 3, "0123456789\r\n漢字漢字 e\u{301}\r\n\ta\r\n  x");
    let (top, bottom) = (screen.term.topmost_line().0, screen.term.bottommost_line().0);
    assert!(top < 0);
    let all = screen.text();
    assert_eq!(screen.select(Simple, (top, 0), (bottom, 6)).unwrap(), all);
    assert_eq!(all, "0123456789\n漢字漢字 e\u{301}\n\ta\n  x");
}

#[test]
fn words() {
    let word = |text: &str, column: usize| Screen::new(30, 2, text).select(Semantic, (0, column), (0, column)).unwrap();
    assert_eq!([word("ab cd ef", 3), word("ab cd ef", 4), word("ab cd ef", 0), word("ab cd ef", 7)], ["cd", "cd", "ab", "ef"]);
    for (text, column, expected) in [
        ("/usr/local/bin:/bin", 2, "/usr/local/bin"), ("--flag=value", 3, "--flag=value"), ("say \"hi there\"", 5, "hi"), ("a.b-c_d~e@f", 4, "a.b-c_d~e@f"),
        ("│x│", 1, "x"), ("it's", 0, "it"), ("a,b", 2, "b"), ("x;y", 0, "x;y"), ("þetta er", 1, "þetta"), ("x\ty", 8, "y"),
    ] {
        assert_eq!(word(text, column), expected, "{text}");
    }
    // Several, whichever way the mouse goes.
    let mut screen = Screen::new(30, 2, "one two three four");
    assert_eq!(screen.select(Semantic, (0, 5), (0, 9)).unwrap(), "two three");
    assert_eq!(screen.select(Semantic, (0, 9), (0, 5)).unwrap(), "two three");
}

#[test]
fn words_go_on_in_the_next_row_only_if_the_line_does() {
    let mut screen = Screen::new(5, 4, "ab cdefgh ij");
    assert_eq!(screen.rows(), ["ab cd", "efgh", "ij", ""].map(String::from));
    for at in [(0, 3), (0, 4), (1, 0), (1, 3)] {
        assert_eq!(screen.select(Semantic, at, at).unwrap(), "cdefgh", "{at:?}");
    }
    let mut screen = Screen::new(5, 4, "abcde\r\nfgh");
    assert_eq!(screen.select(Semantic, (0, 2), (0, 2)).unwrap(), "abcde");
    assert_eq!(screen.select(Semantic, (1, 0), (1, 0)).unwrap(), "fgh");
}

#[test]
fn from_a_bracket_to_its_other_half() {
    let mut screen = Screen::new(40, 2, "f(a[1], {b: (c)}, <d>) x");
    for (at, expected) in [(1, "(a[1], {b: (c)}, <d>)"), (21, "(a[1], {b: (c)}, <d>)"), (3, "[1]"), (5, "[1]"), (8, "{b: (c)}"), (15, "{b: (c)}"), (12, "(c)"), (18, "<d>"), (20, "<d>")] {
        assert_eq!(screen.select(Semantic, (0, at), (0, at)).unwrap(), expected, "{at}");
    }
    // Without one it is a word like any other, also at the very ends.
    let mut screen = Screen::new(6, 2, "(a   )\r\n  b) (");
    screen.print("\x1bc(");
    assert_eq!(screen.select(Semantic, (0, 0), (0, 0)).unwrap(), "(");
    let mut screen = Screen::new(6, 1, ")");
    assert_eq!(screen.select(Semantic, (0, 0), (0, 0)).unwrap(), ")");
}

#[test]
fn whole_lines() {
    let mut screen = Screen::new(5, 5, "one\r\n0123456789ab\r\nend");
    assert_eq!(screen.select(Lines, (0, 1), (0, 1)).unwrap(), "one\n");
    for row in 1..4 {
        assert_eq!(screen.select(Lines, (row, 1), (row, 1)).unwrap(), "0123456789ab\n", "{row}");
    }
    assert_eq!(screen.select(Lines, (4, 0), (2, 0)).unwrap(), "0123456789ab\nend\n");
}

#[test]
fn halves_of_wide_characters() {
    let mut screen = Screen::new(10, 2, "a漢字b");
    assert_eq!(screen.select(Simple, (0, 2), (0, 2)).unwrap(), "漢");
    assert_eq!(screen.select(Simple, (0, 2), (0, 3)).unwrap(), "漢字");
    assert_eq!(screen.select(Semantic, (0, 4), (0, 4)).unwrap(), "a漢字b");
    // With one as the separator.
    let mut term = Term::new(Size { columns: 10, rows: 1 }, 0, "漢".into());
    Processor::new().advance(&mut term, "a漢b漢".as_bytes());
    term.selection = Some(Selection::new(Semantic, point((0, 3)), Side::Left));
    assert_eq!(term.selected_text().unwrap(), "b");
}

#[test]
fn it_may_not_point_outside_of_a_smaller_screen() {
    for kind in [Simple, Semantic, Lines] {
        let mut screen = Screen::new(20, 6, "abc\r\ndef\r\nghi\r\njkl");
        screen.select(kind, (0, 1), (5, 19));
        for (columns, rows) in [(20, 3), (20, 1), (20, 8)] {
            screen.resize(columns, rows);
            let _ = screen.term.selected_text();
        }
        // Another width moves the text about, so there is no telling.
        screen.resize(10, 8);
        assert!(screen.term.selection.is_none());
    }
}

#[test]
fn which_cells_are_shown_as_selected() {
    let mut screen = Screen::new(5, 3, "abcde\r\nfghij\r\nklmno");
    screen.select(Simple, (0, 3), (2, 1));
    let range = screen.term.selection.as_ref().unwrap().range(&screen.term).unwrap();
    let marked: String = (0..3).flat_map(|line| (0..5).map(move |column| point((line, column)))).filter(|p| range.contains(*p)).map(|p| screen.term.grid()[p].c).collect();
    assert_eq!(marked, "defghijkl");
}

#[test]
fn what_scrolls_out_at_the_bottom_of_a_region_is_no_longer_selected() {
    let mut screen = Screen::new(5, 6, "1\r\n2\r\n3\r\n4\r\n5\r\n6\x1b[2;4r");
    assert_eq!(screen.select(SelectionType::Simple, (2, 0), (3, 0)).as_deref(), Some("3\n4"));
    // Down by one: the 4 is gone, and the 5 below the region was never part of it.
    screen.print("\x1b[T");
    assert_eq!(screen.rows(), ["1", "", "2", "3", "5", "6"]);
    assert_eq!(screen.term.selected_text().as_deref().map(str::trim_end), Some("3"));
}
