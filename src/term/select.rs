//! What the mouse has selected.

use super::grid::{Column, Flags, Line, Point};
use super::Term;

/// Which half of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionType {
    Simple,
    /// Whole words, or what is between two brackets.
    Semantic,
    Lines,
}

#[derive(Debug, Clone)]
pub struct Selection {
    pub kind: SelectionType,
    from: (Point, Side),
    to: (Point, Side),
}

/// Both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionRange {
    pub start: Point,
    pub end: Point,
}

impl SelectionRange {
    pub fn contains(&self, point: Point) -> bool {
        self.start <= point && point <= self.end
    }
}

impl Selection {
    pub fn new(kind: SelectionType, point: Point, side: Side) -> Self {
        Self { kind, from: (point, side), to: (point, side) }
    }

    pub fn update(&mut self, point: Point, side: Side) {
        self.to = (point, side);
    }

    fn ordered(&self) -> ((Point, Side), (Point, Side)) {
        if self.from.0 > self.to.0 { (self.to, self.from) } else { (self.from, self.to) }
    }

    pub fn is_empty(&self) -> bool {
        let (start, end) = self.ordered();
        // Nothing between the right half of one cell and the left half of the next.
        let between = start.0.line == end.0.line && start.0.column + 1 == end.0.column;
        self.kind == SelectionType::Simple && (start == end || (between && start.1 == Side::Right && end.1 == Side::Left))
    }

    /// Follows the text when the lines from `top` up to `bottom` move up by `n`. None when it is gone.
    pub fn scrolled(self, top: i32, bottom: i32, n: i32, last_column: Column, last_line: Line) -> Option<Self> {
        let (mut start, mut end) = self.ordered();
        let inside = |line: Line| (line.0 >= top || top == 0) && line.0 < bottom;
        if inside(start.0.line) {
            start.0.line -= n;
            if start.0.line.0 >= bottom && end.0.line.0 < bottom {
                return None;
            }
            start.0.line = start.0.line.min(last_line);
            if start.0.line.0 < top && top != 0 {
                start = (Point::new(Line(top), Column(0)), Side::Left);
            }
        }
        if inside(end.0.line) {
            end.0.line = (end.0.line - n).min(last_line);
            if end.0.line < start.0.line {
                return None;
            }
            if end.0.line.0 >= bottom {
                end = (Point::new(Line(bottom - 1), last_column), Side::Right);
            }
        }
        // Which end the mouse holds stays the same.
        let (from, to) = if self.from.0 > self.to.0 { (end, start) } else { (start, end) };
        Some(Self { kind: self.kind, from, to })
    }

    pub fn touches(&self, first: i32, last: i32) -> bool {
        let (start, end) = self.ordered();
        last >= start.0.line.0 && first <= end.0.line.0
    }

    pub fn range(&self, term: &Term) -> Option<SelectionRange> {
        let grid = term.grid();
        let (mut start, mut end) = self.ordered();
        let (top, bottom) = (grid.topmost_line(), grid.bottommost_line());
        if end.0.line < top {
            return None;
        }
        // The grid may have shrunk since.
        for (point, _) in [&mut start, &mut end] {
            if point.line < top {
                *point = Point::new(top, Column(0));
            } else if point.line > bottom {
                *point = Point::new(bottom, grid.last_column());
            }
            point.column = point.column.min(grid.last_column());
        }
        match self.kind {
            SelectionType::Simple => {
                if self.is_empty() {
                    return None;
                }
                let more = start.0 != end.0;
                if end.1 == Side::Left && more {
                    end.0 = grid.before(end.0).unwrap_or(end.0);
                }
                if start.1 == Side::Right && start.0 != end.0 {
                    start.0 = grid.after(start.0).unwrap_or(start.0);
                }
                (start.0 <= end.0).then_some(SelectionRange { start: start.0, end: end.0 })
            },
            SelectionType::Semantic => {
                if start.0 == end.0
                    && let Some(other) = matching_bracket(term, start.0)
                {
                    return Some(SelectionRange { start: start.0.min(other), end: end.0.max(other) });
                }
                Some(SelectionRange { start: word_start(term, start.0), end: word_end(term, end.0) })
            },
            SelectionType::Lines => {
                let (mut first, mut last) = (start.0.line, end.0.line);
                while first > top && grid[first - 1].wraps() {
                    first -= 1;
                }
                while last < bottom && grid[last].wraps() {
                    last += 1;
                }
                Some(SelectionRange { start: Point::new(first, Column(0)), end: Point::new(last, grid.last_column()) })
            },
        }
    }
}

fn matching_bracket(term: &Term, at: Point) -> Option<Point> {
    let grid = term.grid();
    let this = grid[at].c;
    let (forward, other) = match this {
        '(' => (true, ')'),
        '[' => (true, ']'),
        '{' => (true, '}'),
        '<' => (true, '>'),
        ')' => (false, '('),
        ']' => (false, '['),
        '}' => (false, '{'),
        '>' => (false, '<'),
        _ => return None,
    };
    let mut inside = 0;
    let mut point = at;
    loop {
        point = if forward { grid.after(point)? } else { grid.before(point)? };
        match grid[point].c {
            c if c == other && inside == 0 => return Some(point),
            c if c == other => inside -= 1,
            c if c == this => inside += 1,
            _ => {},
        }
    }
}

/// Whether a word ends at this cell.
fn separates(term: &Term, at: Point) -> bool {
    let cell = &term.grid()[at];
    !cell.flags.intersects(Flags::SPACERS) && term.separators.contains(cell.c)
}

fn word_start(term: &Term, mut at: Point) -> Point {
    let grid = term.grid();
    while let Some(before) = grid.before(at) {
        if before.column == grid.last_column() && !grid[before.line].wraps() {
            break;
        }
        if separates(term, before) {
            // Not on the second half of the separator.
            while grid[at].flags.intersects(Flags::SPACERS)
                && let Some(after) = grid.after(at)
            {
                at = after;
            }
            break;
        }
        at = before;
    }
    at
}

fn word_end(term: &Term, mut at: Point) -> Point {
    let grid = term.grid();
    while at.column < grid.last_column() || grid[at.line].wraps() {
        match grid.after(at) {
            Some(after) if !separates(term, after) => at = after,
            _ => break,
        }
    }
    at
}
