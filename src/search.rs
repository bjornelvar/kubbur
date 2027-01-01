//! Search with Cmd+F: plain text over the grid, scrollback included.
//!
//! `find` is the matching itself. `Search` keeps the results between scans. Output
//! arriving shifts every line number, so matches are stored as of the scan and moved
//! by how much the history has grown since; a rescan corrects whatever that misses.

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use crate::term::Term;
use crate::term::grid::{Column, Flags, Line, Point};
use crate::{blocks, numbers};

/// How soon after one scan the next may start, so a flood of output stays cheap.
pub const RESCAN: Duration = Duration::from_millis(250);

/// A match, both ends inclusive. A match ending in a wide character ends on its spacer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    pub start: Point,
    pub end: Point,
}

fn fold(c: char, exact: bool) -> char {
    if exact {
        return c;
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// Every match of `query` on `lines`, oldest first. Ignores case unless the query has a
/// capital. Soft-wrapped rows are joined, and the spacer cells of wide characters skipped.
pub fn find(term: &Term, query: &str, lines: RangeInclusive<Line>) -> Vec<Match> {
    let exact = query.chars().any(char::is_uppercase);
    let needle: Vec<char> = query.chars().map(|c| fold(c, exact)).collect();
    let mut found = Vec::new();
    if needle.is_empty() {
        return found;
    }
    let grid = term.grid();
    let (mut text, mut at): (Vec<char>, Vec<Point>) = (Vec::new(), Vec::new());
    for l in lines.start().0..=lines.end().0 {
        let row = &grid[Line(l)];
        for c in 0..term.columns() {
            let cell = &row[Column(c)];
            // Nor line numbers, and what is below them.
            let number = cell.c != numbers::TAB && numbers::shown(cell.c).is_some();
            if !number && !cell.flags.intersects(Flags::SPACERS) {
                text.push(fold(cell.c, exact));
                at.push(Point::new(Line(l), Column(c)));
            }
        }
        if l == lines.end().0 || !row.wraps() {
            let mut i = 0;
            while i + needle.len() <= text.len() {
                if text[i..].starts_with(&needle) {
                    let mut end = at[i + needle.len() - 1];
                    if grid[end].flags.contains(Flags::WIDE_CHAR) {
                        end.column += 1;
                    }
                    found.push(Match { start: at[i], end });
                    i += needle.len();
                } else {
                    i += 1;
                }
            }
            text.clear();
            at.clear();
        }
    }
    found
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    /// Look only inside this block.
    pub block: Option<u64>,
    matches: Vec<Match>,
    /// Index into `matches`; the last one is the newest.
    current: usize,
    /// What the terminal looked like at the last scan.
    changes: u64,
    history: usize,
    scanned: Option<Instant>,
    /// A wake-up for the next rescan is already on its way.
    pub waiting: bool,
}

impl Search {
    pub fn new(block: Option<u64>) -> Self {
        Self { block, ..Default::default() }
    }

    pub fn stale(&self, changes: u64) -> bool {
        self.changes != changes
    }

    /// How long until a rescan is allowed.
    pub fn wait(&self) -> Duration {
        self.scanned.map_or(Duration::ZERO, |at| RESCAN.saturating_sub(at.elapsed()))
    }

    /// Find everything again. With `keep`, stay on the match that was current, or the
    /// nearest one; otherwise start from the newest.
    pub fn scan(&mut self, term: &Term, changes: u64, keep: bool) {
        let anchor = self.matches.get(self.current).filter(|_| keep).map(|m| self.absolute(m.start));
        let lines = match self.block {
            Some(id) => blocks::range(term, id).map(|r| r.start..=r.end),
            None => Some(term.topmost_line()..=term.bottommost_line()),
        };
        self.matches = lines.map(|lines| find(term, &self.query, lines)).unwrap_or_default();
        self.history = term.grid().history_size();
        self.changes = changes;
        self.scanned = Some(Instant::now());
        self.waiting = false;
        let newest = self.matches.len().saturating_sub(1);
        self.current = match anchor {
            Some(at) => {
                let found = self.matches.partition_point(|m| self.absolute(m.start) < at);
                found.min(newest)
            },
            None => newest,
        };
    }

    /// Move to the next match, older or newer, wrapping round. Rescans first if needed.
    pub fn step(&mut self, term: &Term, changes: u64, older: bool) {
        if self.stale(changes) {
            self.scan(term, changes, true);
        }
        let n = self.matches.len();
        if n > 0 {
            self.current = if older { (self.current + n - 1) % n } else { (self.current + 1) % n };
        }
    }

    /// Where a point stood counted from the oldest line, which new output leaves alone.
    fn absolute(&self, p: Point) -> (i32, usize) {
        (p.line.0 + self.history as i32, p.column.0)
    }

    /// How far lines have moved up since the scan.
    fn shift(&self, history_now: usize) -> i32 {
        history_now as i32 - self.history as i32
    }

    fn moved(&self, m: &Match, shift: i32) -> Match {
        let up = |p: Point| Point::new(Line(p.line.0 - shift), p.column);
        Match { start: up(m.start), end: up(m.end) }
    }

    pub fn current(&self, history_now: usize) -> Option<Match> {
        self.matches.get(self.current).map(|m| self.moved(m, self.shift(history_now)))
    }

    /// "3 of 17", counting from the newest, or "no matches"; empty before anything is typed.
    pub fn label(&self) -> String {
        match (self.matches.len(), self.query.is_empty()) {
            (_, true) => String::new(),
            (0, false) => "no matches".into(),
            (n, false) => format!("{} of {n}", n - self.current),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// The matches touching `first..=last`, and whether each is the current one.
    pub fn visible(&self, history_now: usize, first: Line, last: Line) -> Vec<(Match, bool)> {
        let shift = self.shift(history_now);
        let from = self.matches.partition_point(|m| m.end.line.0 - shift < first.0);
        let to = self.matches.partition_point(|m| m.start.line.0 - shift <= last.0);
        (from..to.max(from)).map(|i| (self.moved(&self.matches[i], shift), i == self.current)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fuzz::{Rng, seeds};
    use crate::term::parser::Processor;
    use crate::term::{SEPARATORS, Size};

    fn term(columns: usize, rows: usize, input: &str) -> Term {
        let mut term = Term::new(Size { columns, rows }, 10_000, SEPARATORS.into());
        let mut parser = Processor::new();
        parser.advance(&mut term, input.as_bytes());
        term
    }

    fn all(term: &Term, query: &str) -> Vec<((i32, usize), (i32, usize))> {
        let lines = term.topmost_line()..=term.bottommost_line();
        let at = |p: Point| (p.line.0, p.column.0);
        find(term, query, lines).iter().map(|m| (at(m.start), at(m.end))).collect()
    }

    #[test]
    fn finds_oldest_first() {
        let t = term(20, 5, "one two\r\nthree one\r\nonetwo");
        assert_eq!(all(&t, "one"), [((0, 0), (0, 2)), ((1, 6), (1, 8)), ((2, 0), (2, 2))]);
        assert_eq!(all(&t, "nothing"), []);
        assert_eq!(all(&t, ""), []);
    }

    #[test]
    fn case_matters_only_with_capitals() {
        let t = term(20, 5, "Foo foo FOO");
        assert_eq!(all(&t, "foo").len(), 3);
        assert_eq!(all(&t, "Foo"), [((0, 0), (0, 2))]);
        assert_eq!(all(&t, "fOO"), []);
    }

    #[test]
    fn icelandic_letters() {
        let t = term(30, 5, "Þetta þá ÞÁ, Ðorri ðá Áki");
        assert_eq!(all(&t, "þá").len(), 2);
        assert_eq!(all(&t, "Þ").len(), 2);
        assert_eq!(all(&t, "þ").len(), 3);
        assert_eq!(all(&t, "ð").len(), 2);
        assert_eq!(all(&t, "áki").len(), 1);
        assert_eq!(all(&t, "Á").len(), 2);
    }

    #[test]
    fn an_accent_stored_by_itself_is_not_searched_for() {
        // Known, see docs/NOTES.md. Some file names on a Mac are like this.
        let t = term(30, 5, "o\u{301}");
        assert_eq!((all(&t, "ó").len(), all(&t, "o").len()), (0, 1));
    }

    #[test]
    fn wide_characters_do_not_break_matches() {
        let t = term(20, 5, "日本語x");
        // Each wide character takes two cells; a match ending on one ends on its spacer.
        assert_eq!(all(&t, "本語x"), [((0, 2), (0, 6))]);
        assert_eq!(all(&t, "日本"), [((0, 0), (0, 3))]);
        assert_eq!(all(&t, "語"), [((0, 4), (0, 5))]);
    }

    #[test]
    fn matches_span_wrapped_lines_only() {
        let t = term(10, 5, "0123456789abc\r\nxyz");
        assert_eq!(all(&t, "89ab"), [((0, 8), (1, 1))]);
        // A hard line break is not a join.
        assert_eq!(all(&t, "abcxyz"), []);
    }

    #[test]
    fn searches_scrollback_and_a_range() {
        let lines: String = (0..20).map(|n| format!("line {n}\r\n")).collect();
        let t = term(20, 5, &lines);
        assert!(t.grid().history_size() > 10);
        let found = find(&t, "line 1", t.topmost_line()..=t.bottommost_line());
        // line 1 and line 10 to 19.
        assert_eq!(found.len(), 11);
        assert!(found[0].start.line < Line(0));
        let narrow = find(&t, "line 1", found[3].start.line..=found[5].start.line);
        assert_eq!(narrow.len(), 3);
    }

    #[test]
    fn counts_from_the_newest_and_wraps() {
        let t = term(20, 5, "a\r\na\r\na");
        let mut s = Search::new(None);
        s.query = "a".into();
        s.scan(&t, 0, false);
        assert_eq!(s.label(), "1 of 3");
        s.step(&t, 0, true);
        assert_eq!(s.label(), "2 of 3");
        s.step(&t, 0, true);
        assert_eq!(s.label(), "3 of 3");
        s.step(&t, 0, true);
        assert_eq!(s.label(), "1 of 3");
        s.step(&t, 0, false);
        assert_eq!(s.label(), "3 of 3");
        s.query = "q".into();
        s.scan(&t, 0, false);
        assert_eq!(s.label(), "no matches");
    }

    #[test]
    fn follows_new_output() {
        let mut t = term(20, 3, "x1\r\nfoo\r\nx2\r\nx3");
        let mut p = Processor::new();
        let mut s = Search::new(None);
        s.query = "x".into();
        s.scan(&t, 0, false);
        s.step(&t, 0, true);
        let before = s.current(t.grid().history_size()).unwrap();
        let text = |t: &Term, m: Match| t.text(m.start, m.end);
        assert_eq!(text(&t, before), "x");
        assert_eq!(before.start.line, Line(1));
        // Output scrolls everything up; the moved match is still the same text.
        p.advance(&mut t, b"\r\nnew\r\nnew\r\nx4");
        let moved = s.current(t.grid().history_size()).unwrap();
        assert!(moved.start.line < before.start.line);
        assert_eq!(t.grid()[moved.start].c, 'x');
        assert_eq!(t.grid()[Line(moved.start.line.0)][Column(1)].c, '2');
        // After a rescan the same match is still current, and the new one counts as newest.
        s.scan(&t, 1, true);
        assert_eq!(s.label(), "3 of 4");
        assert_eq!(s.current(t.grid().history_size()), Some(moved));
        let visible = s.visible(t.grid().history_size(), Line(0), Line(2));
        assert_eq!(visible.len(), 1);
    }

    #[test]
    fn what_is_in_view_is_marked_also_before_the_next_scan() {
        let mut t = term(20, 3, "");
        let mut p = Processor::new();
        p.advance(&mut t, (0..30).map(|i| format!("{i}x\r\n")).collect::<String>().as_bytes());
        let mut s = Search::new(None);
        s.query = "x".into();
        s.scan(&t, 0, false);
        for more in 0..6 {
            let history = t.grid().history_size();
            for first in [0, -2, -9] {
                let seen = s.visible(history, Line(first), Line(first + 2));
                // All of those that the scan knew of, which are not in the lines that came since.
                let expected: Vec<_> = (first..first + 3).filter(|l| t.grid()[Line(*l)].cells().iter().any(|cell| cell.c == 'x')).collect();
                let got: Vec<_> = seen.iter().map(|(m, _)| m.start.line.0).collect();
                assert_eq!(got, expected, "after {more}, from {first}");
                assert!(seen.iter().all(|(m, _)| t.grid()[m.start].c == 'x'));
            }
            p.advance(&mut t, b"new\r\n");
        }
    }

    #[test]
    fn finds_what_a_plain_search_of_the_text_does() {
        const PARTS: &[&str] = &["a", "b", "ab", "A", " ", "þ", "Þ", "日", "日本", ".", "aab", "\r\n", "\r\n"];
        for seed in 1..=seeds(1000) {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let input: String = (0..rng.below(80)).map(|_| *rng.pick(PARTS)).collect();
            let mut t = term(4 + rng.below(20), 3 + rng.below(6), &input);
            t.resize(Size { columns: 4 + rng.below(20), rows: 3 + rng.below(6) });
            let query: String = (0..1 + rng.below(3)).map(|_| *rng.pick(&["a", "b", "ab", "A", "þ", "Þ", "日", " a", "."])).collect();
            let exact = query.chars().any(char::is_uppercase);
            let fold = |text: &str| if exact { text.to_string() } else { text.to_lowercase() };
            let whole = t.text(Point::new(t.topmost_line(), Column(0)), Point::new(t.bottommost_line(), t.last_column()));
            let found = find(&t, &query, t.topmost_line()..=t.bottommost_line());
            assert_eq!(found.len(), fold(&whole).matches(&query).count(), "seed {seed}: {query:?} in {whole:?}");
            for m in &found {
                // One that ends with its row is copied with the line feed.
                assert_eq!(fold(t.text(m.start, m.end).trim_end_matches('\n')), query, "seed {seed}: {m:?}");
            }
            assert!(found.windows(2).all(|pair| pair[0].end < pair[1].start), "seed {seed}");

            // And those on some of the lines are the ones drawn there.
            let mut search = Search { query, ..Search::new(None) };
            search.scan(&t, 1, false);
            let first = Line(t.topmost_line().0 + rng.below(t.screen_lines()) as i32);
            let last = first + rng.below(5) as i32;
            let seen: Vec<_> = search.visible(t.grid().history_size(), first, last).into_iter().map(|(m, _)| m).collect();
            let want: Vec<_> = found.iter().filter(|m| m.end.line >= first && m.start.line <= last).copied().collect();
            assert_eq!(seen, want, "seed {seed}: {first:?} to {last:?}");
        }
    }

    #[test]
    fn stepping_goes_round_in_both_directions() {
        let t = term(20, 5, "x x x\r\nx");
        let mut search = Search { query: "x".into(), ..Search::new(None) };
        search.scan(&t, 1, false);
        let round = |search: &mut Search, older| (0..4).map(|_| { search.step(&t, 1, older); search.label() }).collect::<Vec<_>>();
        assert_eq!(round(&mut search, true), ["2 of 4", "3 of 4", "4 of 4", "1 of 4"]);
        assert_eq!(round(&mut search, false), ["4 of 4", "3 of 4", "2 of 4", "1 of 4"]);
        // With nothing to step to.
        let mut none = Search { query: "q".into(), ..Search::new(None) };
        none.step(&t, 1, true);
        assert!(none.is_empty() && none.current(0).is_none() && none.visible(0, Line(0), Line(4)).is_empty());
        assert_eq!(Search::new(None).label(), "");
    }

    #[test]
    fn stays_with_a_match_while_others_come_and_go() {
        let (mut t, mut p) = (term(20, 3, "x1\r\nx2\r\nx3"), Processor::new());
        let mut search = Search { query: "x".into(), ..Search::new(None) };
        search.scan(&t, 1, false);
        search.step(&t, 1, true);
        let at = |search: &Search, t: &Term| search.current(t.grid().history_size()).map(|m| t.grid()[Line(m.start.line.0)][Column(1)].c);
        assert_eq!(at(&search, &t), Some('2'));
        p.advance(&mut t, b"\r\nx4\r\nx5");
        search.step(&t, 2, true);
        assert_eq!(at(&search, &t), Some('1'));
        // The one it was on is gone: the nearest.
        t.clear_history();
        search.scan(&t, 3, true);
        assert_eq!((at(&search, &t), search.label().as_str()), (Some('3'), "3 of 3"));
    }

    #[test]
    fn only_inside_the_block_it_was_opened_for() {
        let mut state = crate::session::State::of(Size { columns: 20, rows: 12 }, 100, b"");
        for word in ["one", "two"] {
            state.advance(format!("\x1b]133;A;kubbur=local\x07% \x1b]133;B\x07echo {word}\r\n\x1b]133;C;cmdline_url=x\x07{word}\r\n\x1b]133;D;0;kubbur=local\x07").as_bytes());
        }
        for (block, query, count) in [(Some(0), "o", 3), (Some(1), "o", 3), (None, "o", 6), (Some(1), "one", 0), (Some(9), "o", 0)] {
            let mut search = Search { query: query.into(), ..Search::new(block) };
            search.scan(&state.term, 1, false);
            assert_eq!(search.matches.len(), count, "{query} in {block:?}");
        }
    }
}
