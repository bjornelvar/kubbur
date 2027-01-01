//! Line numbers in front of a file that `cat` prints, see `_kubbur_cat` in `shell/kubbur.zsh`.
//!
//! They are put in here and not by the shell, as only the terminal knows where a line that is too
//! long goes on: what follows starts below the text, not below the number. To the terminal it is
//! still one line, so it is copied and searched as one.

use crate::term::parser::Processor;
use crate::term::{Term, width};

/// The digits, a space and a tab in private characters that no font uses, which tells them apart from
/// the text. A tab is kept as one, since the text does not start where the terminal's tab stops do.
const FIRST: u32 = 0x100000;
pub const SPACE: char = '\u{100020}';
pub const TAB: char = '\u{100009}';

/// What to draw for one of those.
pub fn shown(c: char) -> Option<char> {
    match c {
        SPACE | TAB => Some(' '),
        '\u{100030}'..='\u{100039}' => char::from_u32(c as u32 - FIRST),
        _ => None,
    }
}

/// Where in an escape sequence the output is. Those go to the terminal as they are.
#[derive(Clone, Copy, PartialEq)]
enum Escape {
    No,
    Started,
    Csi,
    /// A title or the like, up to its end.
    Text,
}

pub struct Numbers {
    /// Of the longest number.
    digits: usize,
    line: u32,
    /// The next thing printed is the start of a line.
    fresh: bool,
    escape: Escape,
    /// The first bytes of a character whose others have not come yet.
    held: Vec<u8>,
}

impl Numbers {
    /// For a file of this many lines.
    pub fn new(lines: u32) -> Self {
        Self { digits: lines.max(1).to_string().len(), line: 1, fresh: true, escape: Escape::No, held: Vec::new() }
    }

    /// Where the text starts.
    fn margin(&self) -> usize {
        self.digits + 1
    }

    pub fn print(&mut self, term: &mut Term, parser: &mut Processor, bytes: &[u8]) {
        let mut all = std::mem::take(&mut self.held);
        all.extend_from_slice(bytes);
        let mut rest = &all[..];
        while let Some(&byte) = rest.first() {
            let mut length = 1;
            match byte {
                _ if self.escape != Escape::No => self.escape = after(self.escape, byte),
                0x1b => self.escape = Escape::Started,
                b'\r' | b'\n' => {
                    self.number(term);
                    if byte == b'\n' {
                        term.carriage_return();
                        term.linefeed();
                        self.fresh = true;
                    } else {
                        term.goto_col(self.margin());
                    }
                    rest = &rest[1..];
                    continue;
                },
                b'\t' => {
                    self.make_room(term, 1);
                    let (at, columns) = (term.grid().cursor.point.column.0, term.columns());
                    let width = (8 - at.saturating_sub(self.margin()) % 8).min(columns - at);
                    private(term, std::iter::once(TAB).chain(std::iter::repeat_n(SPACE, width - 1)));
                    rest = &rest[1..];
                    continue;
                },
                b' '..=b'~' => {
                    self.make_room(term, 1);
                    let room = term.columns() - term.grid().cursor.point.column.0;
                    length = rest.iter().take(room).take_while(|b| matches!(b, b' '..=b'~')).count();
                },
                0x80.. => match first_char(rest) {
                    Some((c, len)) => {
                        if let Some(width @ 1..) = width(c) {
                            self.make_room(term, width);
                        }
                        // Not the bytes: the parser would wait for the rest of a broken character.
                        parser.advance(term, c.encode_utf8(&mut [0; 4]).as_bytes());
                        rest = &rest[len..];
                        continue;
                    },
                    None => {
                        self.held = rest.to_vec();
                        return;
                    },
                },
                _ => {},
            }
            parser.advance(term, &rest[..length]);
            rest = &rest[length..];
        }
    }

    /// After the last of it. The next thing starts on a line of its own.
    pub fn end(term: &mut Term) {
        if term.grid().cursor.point.column.0 > 0 {
            term.carriage_return();
            term.linefeed();
        }
    }

    fn number(&mut self, term: &mut Term) {
        if std::mem::take(&mut self.fresh) {
            let number = format!("{:>1$} ", self.line, self.digits);
            private(term, number.chars().filter_map(|c| char::from_u32(FIRST + c as u32)));
            self.line = self.line.saturating_add(1);
        }
    }

    /// Before a character: the number if it is the first of its line, and the empty space below the
    /// number if it is the first of a row.
    fn make_room(&mut self, term: &mut Term, width: usize) {
        self.number(term);
        let (columns, cursor) = (term.columns(), &term.grid().cursor);
        let left = if cursor.input_needs_wrap { 0 } else { columns - cursor.point.column.0 };
        // In a window with hardly room for the number the rest just starts at the edge.
        if left < width && self.margin() + 2 <= columns {
            // Half a wide character does not fit at the end of the row.
            private(term, std::iter::repeat_n(SPACE, left + self.margin()));
        }
    }
}

/// Prints characters of ours, without the colours and lines that the text around them has.
fn private(term: &mut Term, text: impl Iterator<Item = char>) {
    let style = std::mem::take(&mut term.grid_mut().cursor.template);
    text.for_each(|c| term.input(c));
    term.grid_mut().cursor.template = style;
}

fn after(escape: Escape, byte: u8) -> Escape {
    match (escape, byte) {
        (_, 0x1b) => Escape::Started,
        (_, 0x18 | 0x1a) => Escape::No,
        (Escape::Started, b'[') => Escape::Csi,
        (Escape::Started, b']' | b'P' | b'X' | b'^' | b'_') => Escape::Text,
        (Escape::Started, 0x20..=0x2f) => Escape::Started,
        (Escape::Csi, 0x40..=0x7e) | (Escape::Started, _) | (Escape::Text, 0x07) => Escape::No,
        _ => escape,
    }
}

/// The first character and its length in bytes, or None if there is more of it to come.
fn first_char(bytes: &[u8]) -> Option<(char, usize)> {
    let chunk = bytes[..bytes.len().min(4)].utf8_chunks().next()?;
    match chunk.valid().chars().next() {
        Some(c) => Some((c, c.len_utf8())),
        None if bytes.len() < 4 && std::str::from_utf8(bytes).is_err_and(|e| e.error_len().is_none()) => None,
        None => Some(('\u{fffd}', chunk.invalid().len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::without_icons;
    use crate::session::fuzz::{Rng, seeds};
    use crate::term::grid::{Column, Line, Point};
    use crate::term::{SEPARATORS, Size};

    fn numbered(columns: usize, lines: u32, chunks: &[&[u8]]) -> Term {
        let mut term = Term::new(Size { columns, rows: 30 }, 10_000, SEPARATORS.into());
        let (mut parser, mut numbers) = (Processor::new(), Numbers::new(lines));
        for chunk in chunks {
            numbers.print(&mut term, &mut parser, chunk);
        }
        Numbers::end(&mut term);
        term
    }

    /// Row by row, as drawn.
    fn rows(term: &Term) -> Vec<String> {
        let row = |l| (0..term.columns()).map(|c| term.grid()[Line(l)][Column(c)].c).map(|c| shown(c).unwrap_or(c)).collect::<String>();
        (0..term.grid().cursor.point.line.0).map(|l| row(l).trim_end().to_string()).collect()
    }

    fn copied(term: &Term) -> String {
        let end = Point::new(term.bottommost_line(), term.last_column());
        without_icons(&term.text(Point::new(Line(0), Column(0)), end)).trim_end().to_string()
    }

    #[test]
    fn numbers_are_at_the_edge_and_nothing_goes_below_them() {
        // The terminal turns each line feed into two characters.
        let text = "let it = 1;\r\n\r\nabcdefghijklmnopqrstuvwxyz\r\n\tx\ty\r\nlast";
        let term = numbered(12, 5, &[text.as_bytes()]);
        assert_eq!(rows(&term), ["1 let it = 1", "  ;", "2", "3 abcdefghij", "  klmnopqrst", "  uvwxyz", "4         x", "  y", "5 last"]);
        assert_eq!(copied(&term), text.replace('\r', ""));
        let found = |text| crate::search::find(&term, text, Line(0)..=term.bottommost_line()).len();
        assert_eq!([found("ijkl"), found("3"), found(" abc")], [1, 0, 0]);
        // As wide as the last number.
        assert_eq!(rows(&numbered(12, 10, &[b"a\r\nb\r\n"])), [" 1 a", " 2 b"]);
        // One that fills its row exactly does not go on.
        assert_eq!(rows(&numbered(5, 2, &[b"abc\r\nd\r\n"])), ["1 abc", "2 d"]);
    }

    #[test]
    fn wide_characters_and_colours_come_through() {
        let text = "abc日本\u{1b}[31mred e\u{301}\u{1b}[0m\r\n\u{1b}[0m";
        let term = numbered(8, 1, &[text.as_bytes()]);
        assert_eq!(rows(&term), ["1 abc日", "  本 red", "  e"]);
        assert_eq!(copied(&term), "abc日本red e\u{301}");
    }

    #[test]
    fn it_does_not_matter_how_the_text_is_cut() {
        const PARTS: &[&str] = &["abc def", "\r\n", "\t", "日本", "e\u{301}", "\u{1b}[31m", "\u{1b}]0;title\u{7}", "👨\u{200d}👩", "þ", "\u{1b}(B", "\u{8}", "\r"];
        for seed in 1..200 {
            let mut rng = Rng(seed);
            let mut text: Vec<u8> = (0..rng.below(40)).flat_map(|_| rng.pick(PARTS).bytes()).collect();
            if rng.below(3) == 0 {
                text.insert(rng.below(text.len() + 1), 0xe6);
            }
            let columns = 2 + rng.below(20);
            let whole = numbered(columns, 12, &[&text]);
            let bytes: Vec<&[u8]> = text.chunks(1).collect();
            assert_eq!(rows(&numbered(columns, 12, &bytes)), rows(&whole), "seed {seed}");
        }
    }

    #[test]
    fn a_file_is_copied_as_it_is_from_any_width() {
        const PARTS: &[&str] = &["word", "a longer piece", "\t", "日本", "e\u{301}", "þ", "1", " x", "-", "{"];
        for seed in 1..=seeds(400) {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let count = 1 + rng.below(12);
            // White space at the end of a line is not kept by the terminal.
            let lines: Vec<String> = (0..count).map(|_| (0..rng.below(8)).map(|_| *rng.pick(PARTS)).collect::<String>().trim_end().to_string()).collect();
            let text = lines.join("\r\n");
            let columns = 5 + rng.below(40);
            let mut term = numbered(columns, count as u32, &[text.as_bytes()]);
            let want = text.replace('\r', "").trim_end().to_string();
            assert_eq!(all(&term), want, "seed {seed}, {columns} columns");
            term.resize(Size { columns: 5 + rng.below(40), rows: 30 });
            assert_eq!(all(&term), want, "seed {seed}, resized");
        }
    }

    fn all(term: &Term) -> String {
        let (start, end) = (Point::new(term.topmost_line(), Column(0)), Point::new(term.bottommost_line(), term.last_column()));
        without_icons(&term.text(start, end)).trim_end().to_string()
    }
}
