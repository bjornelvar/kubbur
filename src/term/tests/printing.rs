//! Characters: wide ones, those that go on top of others, and where lines break.

use super::*;

#[test]
fn long_lines_go_on_below() {
    let screen = Screen::new(5, 3, "abcdefgh");
    assert_eq!(screen.rows(), ["abcde", "fgh", ""]);
    let wraps: Vec<bool> = (0..3).map(|line| screen.term.grid()[Line(line)].wraps()).collect();
    assert_eq!(wraps, [true, false, false]);
    assert_eq!(screen.text(), "abcdefgh\n");
    // One that fits exactly does not.
    let screen = Screen::new(5, 3, "abcde\r\nf");
    assert_eq!((screen.rows(), screen.text()), (["abcde", "f", ""].map(String::from).to_vec(), "abcde\nf\n".into()));
}

#[test]
fn without_wrapping_the_last_column_is_written_over() {
    assert_eq!(Screen::new(5, 2, "\x1b[?7labcdefgh").rows(), ["abcdh", ""]);
    assert_eq!(Screen::new(5, 2, "\x1b[?7labcdefgh\x1b[?7hi").rows(), ["abcdh", "i"]);
    // A wide one that does not fit is left out.
    assert_eq!(Screen::new(5, 2, "\x1b[?7labcd漢").rows(), ["abcd", ""]);
    assert_eq!(Screen::new(5, 2, "\x1b[?7labc漢").text(), "abc漢\n");
}

#[test]
fn inserting_moves_the_rest_over() {
    assert_eq!(Screen::new(5, 1, "abcd\x1b[2G\x1b[4hXY").rows(), ["aXYbc"]);
    assert_eq!(Screen::new(5, 1, "abcd\x1b[2G\x1b[4hX\x1b[4lY").rows(), ["aXYcd"]);
    assert_eq!(Screen::new(6, 1, "abcd\x1b[2G\x1b[4h漢").text(), "a漢bcd");
    // A wide one pushed half off the edge is gone.
    assert_eq!(Screen::new(5, 1, "abc漢\x1b[1G\x1b[4hX").text(), "Xabc");
    assert_eq!(Screen::new(5, 1, "abcde\x1b[5G\x1b[4hX").rows(), ["abcdX"]);
}

#[test]
fn again() {
    assert_eq!(Screen::new(10, 1, "ab\x1b[3b").rows(), ["abbbb"]);
    assert_eq!(Screen::new(10, 1, "ab\x1b[b\x1b[0b").rows(), ["abbb"]);
    assert_eq!(Screen::new(10, 1, "漢\x1b[2b").text(), "漢漢漢");
    assert_eq!(Screen::new(10, 1, "\x1b[3b").rows(), [""]);
    // In the style of now, over the end of the line.
    let screen = Screen::new(3, 2, "a\x1b[31m\x1b[4b");
    assert_eq!(screen.rows(), ["aaa", "aa"]);
    assert_eq!((screen.cell(0, 0).fg, screen.cell(1, 1).fg), (Color::TEXT, Color::Index(1)));
    assert_eq!(Screen::new(4, 1, "\x1b[?7la\x1b[65535b").rows(), ["aaaa"]);
}

#[test]
fn lines_in_place_of_letters() {
    assert_eq!(Screen::new(10, 1, "\x1b(0lqk\x1b(Blqk").rows(), ["┌─┐lqk"]);
    let all: String = ('_'..='~').collect();
    assert_eq!(Screen::new(40, 1, &format!("\x1b(0{all}")).rows(), [" ◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·"]);
    assert_eq!(Screen::new(10, 1, "\x1b(0ABC 123^").rows(), ["ABC 123^"]);
    // The second set, in and out.
    assert_eq!(Screen::new(10, 1, "\x1b)0q\x0eq\x0fq").rows(), ["q─q"]);
    // Others, such as the British one, are the usual letters.
    assert_eq!(Screen::new(10, 1, "\x1b(Aq#\x1b(%5q").rows(), ["q#q"]);
    assert_eq!(Screen::new(10, 1, "\x1b(0\x1bcq").rows(), ["q"]);
}

#[test]
fn wide_characters_take_two_cells() {
    let screen = Screen::new(6, 2, "a漢b");
    let flags: Vec<Flags> = (0..4).map(|c| screen.cell(0, c).flags).collect();
    assert_eq!(flags, [Flags::empty(), Flags::WIDE_CHAR, Flags::WIDE_CHAR_SPACER, Flags::empty()]);
    assert_eq!(screen.cursor(), (0, 4));
    // At the edge it goes to the next row whole, and the line is still one.
    let screen = Screen::new(4, 2, "abc漢d");
    assert_eq!(screen.cell(0, 3).flags, Flags::LEADING_WIDE_CHAR_SPACER | Flags::WRAPLINE);
    assert_eq!((screen.cell(1, 0).c, screen.cursor(), screen.text()), ('漢', (1, 3), "abc漢d".into()));
    let screen = Screen::new(4, 2, "ab漢d");
    assert_eq!((screen.cell(0, 2).c, screen.cell(1, 0).c), ('漢', 'd'));
    // The smallest screen there can be.
    assert_eq!(Screen::new(0, 0, "漢字").rows().len(), 2);
    assert_eq!(Screen::new(2, 2, "a漢字").text(), "a漢字");
}

#[test]
fn writing_over_half_of_a_wide_character_takes_both() {
    for (input, expected) in [
        ("漢字\x1b[1Gx", "x 字"), ("漢字\x1b[2Gx", " x字"), ("漢字\x1b[3Gx", "漢x"), ("漢字\x1b[2G語", " 語"), ("漢字\x1b[1G語", "語字"),
        ("漢字\x1b[2Gxy", " xy"), ("a漢\x1b[1G語", "語"), ("漢字\x1b[2G\x1b[X", "  字"), ("漢字\x1b[2G\x1b[P", " 字"), ("漢字\x1b[3G\x1b[1K", ""),
    ] {
        let screen = Screen::new(6, 1, input);
        assert_eq!(screen.text(), expected, "{input:?}");
    }
    // And then the row above no longer leaves a cell for it.
    let screen = Screen::new(4, 2, "abc漢\x1b[2;1Hx");
    assert!(!screen.cell(0, 3).flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
}

#[test]
fn marks_go_on_top() {
    let screen = Screen::new(10, 2, "e\u{301}x漢\u{300}\u{301}y");
    assert_eq!((screen.cell(0, 0).marks(), screen.cell(0, 1).marks(), screen.cell(0, 2).marks()), (&['\u{301}'][..], &[][..], &['\u{300}', '\u{301}'][..]));
    assert_eq!((screen.text(), screen.cursor()), ("e\u{301}x漢\u{300}\u{301}y\n".into(), (0, 5)));
    // On the last column, before the line goes on, and with nothing before it.
    assert_eq!(Screen::new(3, 2, "abc\u{301}d").text(), "abc\u{301}d");
    assert_eq!(Screen::new(3, 1, "\u{301}a").cell(0, 0).c, 'a');
    assert_eq!(Screen::new(3, 2, "ab漢\u{301}").text(), "ab漢\u{301}");
    // They are gone with their character.
    assert!(Screen::new(3, 1, "e\u{301}\rx").cell(0, 0).marks().is_empty());
    // No more than anyone could see.
    let many = Screen::new(3, 1, &format!("e{}", "\u{301}".repeat(5000)));
    assert_eq!(many.cell(0, 0).marks().len(), 32);
}

#[test]
fn emoji_of_several_parts() {
    // As many cells as zsh counts: each part its own, with what joins them on top.
    let screen = Screen::new(20, 1, "👨\u{200d}👩\u{200d}👧!");
    assert_eq!((screen.cell(0, 0).marks(), screen.cell(0, 6).c), (&['\u{200d}'][..], '!'));
    assert_eq!(screen.text(), "👨\u{200d}👩\u{200d}👧!");
    assert_eq!(Screen::new(20, 1, "❤\u{fe0f}!").cell(0, 1).c, '!');
}

#[test]
fn tabs_are_copied_as_tabs() {
    assert_eq!(Screen::new(20, 1, "a\tb").text(), "a\tb");
    assert_eq!(Screen::new(20, 1, "\t\tb").text(), "\t\tb");
    assert_eq!(Screen::new(20, 1, "a\tb").cell(0, 8).c, 'b');
    // Over text it only moves.
    assert_eq!(Screen::new(20, 1, "abcdefghij\r\tX").text(), "abcdefghXj");
    // Written over, the rest of it is spaces.
    assert_eq!(Screen::new(20, 1, "a\tb\x1b[2Gx").text(), "ax      b");
    assert_eq!(Screen::new(8, 2, "abcdefgh\tx").text(), "abcdefghx");
}

#[test]
fn spaces_at_the_end_are_not_copied_unless_the_line_goes_on() {
    assert_eq!(Screen::new(10, 2, "a   \r\n  b").text(), "a\n  b");
    assert_eq!(Screen::new(4, 2, "a   b").text(), "a   b");
    let screen = Screen::new(10, 4, "one\r\n\r\ntwo");
    assert_eq!(screen.text(), "one\n\ntwo\n");
    let part = |from: (i32, usize), to: (i32, usize)| screen.term.text(Point::new(Line(from.0), Column(from.1)), Point::new(Line(to.0), Column(to.1)));
    assert_eq!([part((0, 1), (0, 1)), part((0, 1), (0, 9)), part((0, 2), (2, 0)), part((0, 5), (0, 8)), part((1, 0), (1, 9))], ["n", "ne", "e\n\nt", "", ""]);
}

#[test]
fn every_character_there_is() {
    // None of them panics, moves the cursor further than its width or leaves half of itself.
    let mut screen = Screen::new(7, 2, "");
    for c in ('\u{a0}'..=char::MAX).step_by(7) {
        screen.print("\x1b[H");
        screen.term.input(c);
        let moved = screen.cursor().1;
        assert_eq!(Some(moved), width(c), "{c:?}");
    }
}
