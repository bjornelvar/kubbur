//! Where the cursor goes.

use super::*;

/// Where it is after each input, on a new screen of 10 by 5.
fn check(before: &str, cases: &[(&str, (i32, usize))]) {
    for (input, expected) in cases {
        let screen = Screen::new(10, 5, &format!("{before}{input}"));
        assert_eq!(screen.cursor(), *expected, "{before:?} then {input:?}");
    }
}

#[test]
fn to_a_place() {
    check("", &[
        ("\x1b[3;4H", (2, 3)), ("\x1b[3;4f", (2, 3)), ("\x1b[H", (0, 0)), ("\x1b[0;0H", (0, 0)), ("\x1b[3H", (2, 0)), ("\x1b[;5H", (0, 4)),
        ("\x1b[3;H", (2, 0)), ("\x1b[99;99H", (4, 9)), ("\x1b[65535;65535H", (4, 9)), ("\x1b[99999999999;1H", (4, 0)), ("\x1b[003;04H", (2, 3)),
    ]);
    check("\x1b[3;4H", &[
        ("\x1b[7G", (2, 6)), ("\x1b[7`", (2, 6)), ("\x1b[G", (2, 0)), ("\x1b[99G", (2, 9)), ("\x1b[5d", (4, 3)), ("\x1b[d", (0, 3)), ("\x1b[99d", (4, 3)),
    ]);
}

#[test]
fn by_some_steps() {
    check("\x1b[3;4H", &[
        ("\x1b[A", (1, 3)), ("\x1b[0A", (1, 3)), ("\x1b[1A", (1, 3)), ("\x1b[2A", (0, 3)), ("\x1b[99A", (0, 3)),
        ("\x1b[B", (3, 3)), ("\x1b[2B", (4, 3)), ("\x1b[99B", (4, 3)), ("\x1b[e", (3, 3)), ("\x1b[65535B", (4, 3)),
        ("\x1b[C", (2, 4)), ("\x1b[3C", (2, 6)), ("\x1b[99C", (2, 9)), ("\x1b[a", (2, 4)), ("\x1b[65535C", (2, 9)),
        ("\x1b[D", (2, 2)), ("\x1b[3D", (2, 0)), ("\x1b[99D", (2, 0)),
        ("\x1b[E", (3, 0)), ("\x1b[2E", (4, 0)), ("\x1b[9E", (4, 0)), ("\x1b[F", (1, 0)), ("\x1b[2F", (0, 0)), ("\x1b[9F", (0, 0)),
    ]);
}

#[test]
fn by_control_characters() {
    check("\x1b[3;4H", &[
        ("\r", (2, 0)), ("\n", (3, 3)), ("\x0b", (3, 3)), ("\x0c", (3, 3)), ("\r\n", (3, 0)), ("\x08", (2, 2)), ("\x08\x08\x08\x08\x08", (2, 0)),
        ("\n\n\n\n", (4, 3)), ("\x1bD", (3, 3)), ("\x1bE", (3, 0)), ("\x1bM", (1, 3)), ("\x1bM\x1bM\x1bM", (0, 3)), ("\0\x01\x02\x05\x10\x7f", (2, 3)),
    ]);
}

#[test]
fn past_the_last_column_it_waits_for_the_next_character() {
    let full = "0123456789";
    check(full, &[
        ("", (0, 9)), ("x", (1, 1)), ("\r", (0, 0)), ("\n", (1, 9)), ("\x08", (0, 8)), ("\x1b[D", (0, 8)), ("\x1b[C", (0, 9)), ("\x1b[B", (1, 9)),
        ("\x1b[31m", (0, 9)), ("\x1b[31mx", (1, 1)), ("\x1b]0;t\x07x", (1, 1)), ("\x1b[9C\x1b[K", (0, 9)),
    ]);
    // Moved, even to where it is already, the last character is written over.
    for input in ["\x1b[C", "\x1b[10G", "\x1b[1;10H", "\x1b[1A"] {
        assert_eq!(Screen::new(10, 2, &format!("{full}{input}x")).rows(), ["012345678x", ""], "{input:?}");
    }
    assert_eq!(Screen::new(10, 2, &format!("{full}\x1b[6n")).replies(), "\x1b[1;10R");
}

#[test]
fn tab_stops() {
    let at = |input: &str| Screen::new(30, 2, input).cursor().1;
    assert_eq!([at("\t"), at("1234567\t"), at("12345678\t"), at("\t\t\t"), at("\t\t\t\t\t\t")], [8, 8, 16, 24, 29]);
    assert_eq!([at("\x1b[I"), at("\x1b[2I"), at("\x1b[99I"), at("\x1b[65535I")], [8, 16, 29, 29]);
    assert_eq!([at("\x1b[20G\x1b[Z"), at("\x1b[20G\x1b[2Z"), at("\x1b[17G\x1b[Z"), at("\x1b[20G\x1b[99Z"), at("\x1b[Z")], [16, 8, 8, 0, 0]);
    // One more, one less, none at all and as they were.
    assert_eq!(at("\x1b[4G\x1bH\r\t"), 3);
    assert_eq!(at("\x1b[9G\x1b[g\r\t"), 16);
    assert_eq!(at("\x1b[9G\x1b[0g\r\t"), 16);
    assert_eq!(at("\x1b[3g\t"), 29);
    assert_eq!(at("\x1b[3g\x1b[?5W\t"), 8);
    assert_eq!(at("\x1b[3g\x1b[5G\x1bH\x1b[20G\x1b[Z"), 4);
}

#[test]
fn tab_stops_when_the_width_changes() {
    let mut screen = Screen::new(10, 2, "\x1b[4G\x1bH");
    screen.resize(40, 2);
    let mut stops = Vec::new();
    screen.print("\r");
    for _ in 0..7 {
        screen.print("\t");
        stops.push(screen.cursor().1);
    }
    assert_eq!(stops, [3, 8, 16, 24, 32, 39, 39]);
}

#[test]
fn it_comes_back_to_where_it_was_saved() {
    for (save, restore) in [("\x1b7", "\x1b8"), ("\x1b[s", "\x1b[u")] {
        let screen = Screen::new(10, 5, &format!("\x1b[2;3H\x1b[1;31m\x1b(0{save}\x1b[0m\x1b(B\x1b[5;5H{restore}q"));
        assert_eq!(screen.cursor(), (1, 3));
        let cell = screen.cell(1, 2);
        assert_eq!((cell.c, cell.fg, cell.flags), ('─', Color::Index(1), Flags::BOLD));
    }
    // Nothing was saved: the corner.
    check("\x1b[3;4H", &[("\x1b8", (0, 0)), ("\x1b[u", (0, 0))]);
    // That it waits behind the last column is saved too.
    assert_eq!(Screen::new(5, 2, "abcde\x1b7\x1b[H\x1b8x").rows(), ["abcde", "x"]);
}

#[test]
fn a_saved_place_that_is_gone_is_the_nearest_there_is() {
    let mut screen = Screen::new(10, 5, "\x1b[5;10H\x1b7\x1b[H");
    screen.resize(4, 2);
    screen.print("\x1b8");
    assert_eq!(screen.cursor(), (1, 3));
    screen.print("x");
    assert_eq!(screen.cell(1, 3).c, 'x');
}

#[test]
fn counting_from_the_scroll_region() {
    check("\x1b[2;4r\x1b[?6h", &[
        ("", (1, 0)), ("\x1b[H", (1, 0)), ("\x1b[2;3H", (2, 2)), ("\x1b[9;3H", (3, 2)), ("\x1b[3d", (3, 0)), ("\x1b[9d", (3, 0)),
        ("\x1b[9B", (3, 0)), ("\x1b[3d\x1b[9A", (1, 0)),
    ]);
    // Turned off it counts from the top again, and can go anywhere.
    check("\x1b[2;4r\x1b[?6h\x1b[?6l", &[("\x1b[H", (0, 0)), ("\x1b[9;1H", (4, 0))]);
    // Setting the region goes to its start, or the screen's.
    check("\x1b[3;3H", &[("\x1b[2;4r", (0, 0)), ("\x1b[?6h\x1b[2;4r", (1, 0)), ("\x1b[r", (0, 0))]);
}

#[test]
fn where_to_draw_it() {
    let drawn = |input: &str| {
        let (point, shape) = Screen::new(10, 2, input).term.cursor();
        (point.line.0, point.column.0, shape)
    };
    use CursorShape::*;
    assert_eq!(drawn("ab"), (0, 2, Some(Block)));
    assert_eq!(drawn("ab\x1b[?25l"), (0, 2, None));
    assert_eq!(drawn("ab\x1b[?25l\x1b[?25h"), (0, 2, Some(Block)));
    // On either half of a wide character it covers all of it.
    assert_eq!((drawn("漢\x1b[1G"), drawn("漢\x1b[2G")), ((0, 0, Some(Block)), (0, 0, Some(Block))));
    for (input, shape) in [("0", Block), ("1", Block), ("2", Block), ("3", Underline), ("4", Underline), ("5", Beam), ("6", Beam)] {
        assert_eq!(drawn(&format!("\x1b[5 q\x1b[{input} q")).2, Some(shape), "{input}");
    }
    assert_eq!(drawn("\x1b[3 q\x1b[7 q").2, Some(Underline));
}
