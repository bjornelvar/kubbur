//! The cells: what is on the screen, and above it what has scrolled off.
//!
//! Line 0 is the top of the screen; the history has negative numbers. How rows are joined and
//! split when the width changes follows `alacritty_terminal`, which this replaced.

use std::collections::VecDeque;
use std::ops::{Add, AddAssign, Index, IndexMut, Sub, SubAssign};
use std::sync::Arc;

use crate::config::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Line(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Column(pub usize);

/// In reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Point {
    pub line: Line,
    pub column: Column,
}

impl Point {
    pub fn new(line: Line, column: Column) -> Self {
        Self { line, column }
    }
}

macro_rules! numbers {
    ($name:ident, $number:ty) => {
        impl Add<$number> for $name {
            type Output = Self;

            fn add(self, n: $number) -> Self {
                Self(self.0 + n)
            }
        }

        impl Sub<$number> for $name {
            type Output = Self;

            fn sub(self, n: $number) -> Self {
                Self(self.0 - n)
            }
        }

        impl AddAssign<$number> for $name {
            fn add_assign(&mut self, n: $number) {
                self.0 += n;
            }
        }

        impl SubAssign<$number> for $name {
            fn sub_assign(&mut self, n: $number) {
                self.0 -= n;
            }
        }
    };
}

numbers!(Line, i32);
numbers!(Column, usize);

/// 0 to 255 are the usual numbers, then what the theme or the program has for these.
pub const FOREGROUND: usize = 256;
pub const BACKGROUND: usize = 257;
pub const CURSOR: usize = 258;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Index(u16),
    Rgb(Rgb),
}

impl Color {
    pub const TEXT: Self = Self::Index(FOREGROUND as u16);
    pub const GROUND: Self = Self::Index(BACKGROUND as u16);
}

crate::flags::flags! {
    Flags: u16 {
        INVERSE = 1,
        BOLD = 1 << 1,
        ITALIC = 1 << 2,
        UNDERLINE = 1 << 3,
        /// The line goes on in the next row.
        WRAPLINE = 1 << 4,
        WIDE_CHAR = 1 << 5,
        /// The second half of a wide character.
        WIDE_CHAR_SPACER = 1 << 6,
        DIM = 1 << 7,
        HIDDEN = 1 << 8,
        STRIKEOUT = 1 << 9,
        /// At the end of a row that a wide character did not fit in.
        LEADING_WIDE_CHAR_SPACER = 1 << 10,
        /// Either half of a wide character.
        WIDE = 1 << 5 | 1 << 6,
        /// Cells that go with a wide character and have none of their own.
        SPACERS = 1 << 6 | 1 << 10,
    }
}

/// What few cells have.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extra {
    /// Characters of no width, drawn on top.
    pub marks: Vec<char>,
    pub underline: Option<Color>,
    pub link: Option<Arc<str>>,
    /// The command block this belongs to and which part of it, see `blocks.rs`.
    pub tag: Option<(u64, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub c: char,
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
    pub extra: Option<Arc<Extra>>,
}

// There are many: a full history of 10,000 rows of 200 is 48 MB.
const _: () = assert!(size_of::<Cell>() == 24);

impl Default for Cell {
    fn default() -> Self {
        Self::blank(Color::GROUND)
    }
}

impl Cell {
    pub fn blank(bg: Color) -> Self {
        Self { c: ' ', fg: Color::TEXT, bg, flags: Flags::empty(), extra: None }
    }

    pub fn marks(&self) -> &[char] {
        self.extra.as_ref().map_or(&[], |extra| &extra.marks)
    }

    pub fn underline(&self) -> Option<Color> {
        self.extra.as_ref()?.underline
    }

    pub fn link(&self) -> Option<&str> {
        self.extra.as_ref()?.link.as_deref()
    }

    pub fn tag(&self) -> Option<(u64, u32)> {
        self.extra.as_ref()?.tag
    }

    /// Changes what few cells have, and drops it if nothing is left.
    pub fn edit_extra(&mut self, edit: impl FnOnce(&mut Extra)) {
        let mut extra = self.extra.take().unwrap_or_default();
        edit(Arc::make_mut(&mut extra));
        self.extra = (*extra != Extra::default()).then_some(extra);
    }

    /// Nothing to see, and not part of a line that goes on.
    pub fn is_empty(&self) -> bool {
        let seen = Flags::INVERSE | Flags::UNDERLINE | Flags::STRIKEOUT | Flags::WRAPLINE | Flags::SPACERS;
        matches!(self.c, ' ' | '\t')
            && self.bg == Color::GROUND
            && self.fg == Color::TEXT
            && !self.flags.intersects(seen)
            && self.marks().is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    cells: Vec<Cell>,
    /// The cells from here on are blank and alike, so that clearing a short line is cheap.
    used: usize,
}

impl Row {
    fn new(columns: usize) -> Self {
        Self { cells: vec![Cell::default(); columns], used: 0 }
    }

    fn from(mut cells: Vec<Cell>, columns: usize) -> Self {
        let used = cells.len();
        cells.resize(columns.max(used), Cell::default());
        Self { cells, used }
    }

    pub fn clear(&mut self, bg: Color) {
        if self.cells.last().is_some_and(|last| last.bg != bg) {
            self.used = self.cells.len();
        }
        self.cells[..self.used].fill(Cell::blank(bg));
        self.used = 0;
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// For changing cells before `end`.
    pub fn cells_mut(&mut self, end: usize) -> &mut [Cell] {
        self.used = self.used.max(end);
        &mut self.cells[..end]
    }

    pub fn wraps(&self) -> bool {
        self.cells.last().is_some_and(|last| last.flags.contains(Flags::WRAPLINE))
    }

    fn set_wraps(&mut self, on: bool) {
        self.used = self.cells.len();
        if let Some(last) = self.cells.last_mut() {
            last.flags.set(Flags::WRAPLINE, on);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.iter().all(Cell::is_empty)
    }

    /// The columns up to the last with something in it.
    pub fn length(&self) -> usize {
        if self.wraps() {
            return self.cells.len();
        }
        self.cells.iter().rposition(|cell| cell.c != ' ' || !cell.marks().is_empty()).map_or(0, |last| last + 1)
    }

    /// Cuts off what is beyond `columns`, less the empty cells at its end.
    fn cut(&mut self, columns: usize) -> Vec<Cell> {
        if self.cells.len() <= columns {
            return Vec::new();
        }
        let mut rest = self.cells.split_off(columns);
        self.used = self.used.min(columns);
        rest.truncate(rest.iter().rposition(|cell| !cell.is_empty()).map_or(0, |last| last + 1));
        rest
    }
}

impl Index<Column> for Row {
    type Output = Cell;

    fn index(&self, column: Column) -> &Cell {
        &self.cells[column.0]
    }
}

impl IndexMut<Column> for Row {
    fn index_mut(&mut self, column: Column) -> &mut Cell {
        self.used = self.used.max(column.0 + 1);
        &mut self.cells[column.0]
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cursor {
    pub point: Point,
    /// What the next character looks like.
    pub template: Cell,
    /// Which of the four character sets have lines in place of small letters.
    pub drawing: [bool; 4],
    /// Something was printed in the last column: the next character goes on the next row.
    pub input_needs_wrap: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Scroll {
    /// Positive is back.
    Delta(i32),
    PageUp,
    PageDown,
    Top,
    Bottom,
}

#[derive(Debug, Clone)]
pub struct Grid {
    pub cursor: Cursor,
    pub saved: Cursor,
    /// The history, then the screen.
    rows: VecDeque<Row>,
    columns: usize,
    lines: usize,
    /// How many lines the view is scrolled back.
    offset: usize,
    max_history: usize,
}

impl Grid {
    pub fn new(columns: usize, lines: usize, max_history: usize) -> Self {
        let rows = (0..lines).map(|_| Row::new(columns)).collect();
        Self { cursor: Cursor::default(), saved: Cursor::default(), rows, columns, lines, offset: 0, max_history }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn screen_lines(&self) -> usize {
        self.lines
    }

    pub fn history_size(&self) -> usize {
        self.rows.len() - self.lines
    }

    pub fn topmost_line(&self) -> Line {
        Line(-(self.history_size() as i32))
    }

    pub fn bottommost_line(&self) -> Line {
        Line(self.lines as i32 - 1)
    }

    pub fn last_column(&self) -> Column {
        Column(self.columns - 1)
    }

    pub fn display_offset(&self) -> usize {
        self.offset
    }

    fn at(&self, line: i32) -> usize {
        (self.history_size() as i32 + line) as usize
    }

    pub fn cursor_cell(&mut self) -> &mut Cell {
        let point = self.cursor.point;
        &mut self[point]
    }

    /// The cell before this one, if any.
    pub fn before(&self, point: Point) -> Option<Point> {
        match point.column.0 {
            0 if point.line <= self.topmost_line() => None,
            0 => Some(Point::new(point.line - 1, self.last_column())),
            c => Some(Point::new(point.line, Column(c - 1))),
        }
    }

    pub fn after(&self, point: Point) -> Option<Point> {
        match point.column < self.last_column() {
            true => Some(Point::new(point.line, point.column + 1)),
            false if point.line >= self.bottommost_line() => None,
            false => Some(Point::new(point.line + 1, Column(0))),
        }
    }

    pub fn scroll_display(&mut self, scroll: Scroll) {
        let history = self.history_size();
        self.offset = match scroll {
            Scroll::Delta(n) => (self.offset as i64 + n as i64).clamp(0, history as i64) as usize,
            Scroll::PageUp => (self.offset + self.lines).min(history),
            Scroll::PageDown => self.offset.saturating_sub(self.lines),
            Scroll::Top => history,
            Scroll::Bottom => 0,
        };
    }

    pub fn clear_history(&mut self) {
        self.rows.drain(..self.history_size());
        self.offset = 0;
    }

    pub fn clear_rows(&mut self, lines: std::ops::Range<i32>) {
        let bg = self.cursor.template.bg;
        for line in lines {
            self[Line(line)].clear(bg);
        }
    }

    /// Moves the lines from `start` up to `end` up by `n` and clears those that come in. From the
    /// top of the screen they go into the history.
    pub fn scroll_up(&mut self, start: i32, end: i32, n: usize) {
        let n = n.min((end - start).max(0) as usize);
        if start != 0 {
            for line in start..end - n as i32 {
                let (to, from) = (self.at(line), self.at(line + n as i32));
                self.rows.swap(to, from);
            }
            return self.clear_rows(end - n as i32..end);
        }
        // Someone who has scrolled back keeps looking at the same lines.
        if self.offset != 0 {
            self.offset = (self.offset + n).min(self.max_history);
        }
        let bg = self.cursor.template.bg;
        for _ in 0..n {
            let mut row = match self.history_size() == self.max_history {
                true => self.rows.pop_front().unwrap(),
                false => Row::new(self.columns),
            };
            row.clear(bg);
            let below = self.lines - end as usize;
            self.rows.insert(self.rows.len() - below, row);
        }
    }

    pub fn scroll_down(&mut self, start: i32, end: i32, n: usize) {
        let n = n.min((end - start).max(0) as usize) as i32;
        for line in (start + n..end).rev() {
            let (to, from) = (self.at(line), self.at(line - n));
            self.rows.swap(to, from);
        }
        self.clear_rows(start..start + n);
    }

    /// Clears the screen by moving what is on it into the history.
    pub fn clear_viewport(&mut self) {
        let last = (0..self.lines as i32).rev().find(|line| !self[Line(*line)].is_empty());
        let used = last.map_or(0, |last| last + 1);
        self.scroll_up(0, self.lines as i32, used as usize);
        self.clear_rows(0..self.lines as i32 - used);
    }

    pub fn reset(&mut self) {
        self.clear_history();
        (self.cursor, self.saved) = Default::default();
        self.clear_rows(0..self.lines as i32);
    }

    /// `reflow`: lines too long for a row go on in the next one, and are joined again.
    pub fn resize(&mut self, reflow: bool, columns: usize, lines: usize) {
        // Whatever comes in new is blank.
        let template = std::mem::take(&mut self.cursor.template);
        if lines > self.lines {
            self.grow_lines(lines);
        } else if lines < self.lines {
            self.shrink_lines(lines);
        }
        if columns > self.columns {
            self.grow_columns(reflow, columns);
        } else if columns < self.columns {
            self.shrink_columns(reflow, columns);
        }
        self.cursor.template = template;
    }

    /// Lines come back from the history, and when there are no more the rest is empty space below.
    fn grow_lines(&mut self, lines: usize) {
        let added = lines - self.lines;
        let back = added.min(self.history_size());
        self.rows.extend((back..added).map(|_| Row::new(self.columns)));
        self.lines = lines;
        self.saved.point.line += back as i32;
        self.cursor.point.line += back as i32;
        self.offset = self.offset.saturating_sub(added).min(self.history_size());
    }

    /// Lines below the cursor go first, then those at the top into the history.
    fn shrink_lines(&mut self, lines: usize) {
        let last = Line(lines as i32 - 1);
        let up = (self.cursor.point.line.0 - last.0).max(0) as usize;
        self.scroll_up(0, self.lines as i32, up);
        self.cursor.point.line = self.cursor.point.line.min(last);
        self.saved.point.line = self.saved.point.line.min(last);
        self.rows.truncate(self.rows.len() - (self.lines - lines));
        self.lines = lines;
    }

    /// How many rows there are below the cursor's.
    fn below_cursor(&self) -> usize {
        (self.lines as i32 - self.cursor.point.line.0 - 1) as usize
    }

    fn grow_columns(&mut self, reflow: bool, columns: usize) {
        self.columns = columns;
        // The place after the last column is a real one now.
        if self.cursor.input_needs_wrap && reflow {
            self.cursor.input_needs_wrap = false;
            self.cursor.point.column += 1;
        }

        let old = std::mem::take(&mut self.rows);
        let mut rows: VecDeque<Row> = VecDeque::with_capacity(old.len());
        // Lines the cursor has moved up.
        let mut moved = 0;
        // `below`: how many rows of the old ones there are below this one.
        for (below, mut row) in (0..old.len()).rev().zip(old) {
            let above = match rows.back_mut() {
                Some(above) if reflow && above.cells.len() < columns && above.wraps() => above,
                _ => {
                    rows.push_back(row);
                    continue;
                },
            };
            above.set_wraps(false);
            // A wide character that did not fit there may do so now.
            if above.cells.last().is_some_and(|last| last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)) {
                above.cells.pop();
            }

            // Take as many cells as fit, but not half a wide character.
            let end = above.cells.len();
            let mut room = columns - end;
            let mut take = room.min(row.cells.len());
            let split = row.cells[take - 1].flags.contains(Flags::WIDE_CHAR);
            if split {
                room -= 1;
                take -= 1;
            }
            above.cells.extend(row.cells.drain(..take));
            if split {
                let mut spacer = Cell::default();
                spacer.flags.insert(Flags::LEADING_WIDE_CHAR_SPACER);
                above.cells.push(spacer);
            }
            above.used = above.cells.len();
            row.used = row.used.saturating_sub(take);

            let below_cursor = self.below_cursor();
            if below == below_cursor {
                // It goes up with the cells it is on. That row may be in the history.
                let column = self.cursor.point.column.0;
                let mut up = column < room;
                self.cursor.point.column = Column(if up { end + column } else { column - room });
                // Nothing of the cursor's row is left: it goes to the end of the one above.
                if column == room && row.is_empty() {
                    self.cursor.input_needs_wrap = true;
                    self.cursor.point.column = self.last_column();
                    up = true;
                }
                if up && row.is_empty() {
                    continue;
                }
                moved += up as usize;
            } else if row.is_empty() {
                // The row is gone.
                if below < self.offset {
                    self.offset -= 1;
                }
                if below < below_cursor {
                    self.cursor.point.line += 1;
                }
                continue;
            }
            above.set_wraps(true);
            rows.push_back(row);
        }

        // At least a screenful.
        if rows.len() < self.lines {
            let missing = self.lines - rows.len();
            self.cursor.point.line = Line((self.cursor.point.line.0 - missing as i32).max(0));
            rows.extend((0..missing).map(|_| Row::new(columns)));
        }
        // Lines come back from the history to where the cursor was, or the cursor moves up.
        if moved != 0 {
            let available = self.below_cursor().min(rows.len() - self.lines);
            let over = moved.saturating_sub(available);
            rows.truncate(rows.len() + over - moved);
            self.cursor.point.line = Line((self.cursor.point.line.0 - over as i32).max(0));
        }
        for row in &mut rows {
            // The old cells may have a background that these do not.
            row.used = row.cells.len();
            row.cells.resize(columns.max(row.cells.len()), Cell::default());
        }
        self.rows = rows;
        self.offset = self.offset.min(self.history_size());
    }

    fn shrink_columns(&mut self, reflow: bool, columns: usize) {
        self.columns = columns;
        if self.cursor.input_needs_wrap && reflow {
            self.cursor.input_needs_wrap = false;
            self.cursor.point.column += 1;
        }

        let old = std::mem::take(&mut self.rows);
        let mut rows: VecDeque<Row> = VecDeque::with_capacity(old.len());
        // What did not fit in the row above, and goes in front of the next one.
        let mut carried: Vec<Cell> = Vec::new();
        let mut with_cursor = false;
        for (below, mut row) in (0..old.len()).rev().zip(old) {
            if !carried.is_empty() {
                if below == self.below_cursor() && !std::mem::take(&mut with_cursor) {
                    self.cursor.point.column += carried.len();
                }
                row.used += carried.len();
                carried.append(&mut row.cells);
                row.cells = std::mem::take(&mut carried);
            }

            loop {
                let mut rest = row.cut(columns);
                // Empty cells before the cursor are there on purpose.
                let holds_cursor = below == self.below_cursor() && self.cursor.point.column.0 > columns;
                if !reflow || (rest.is_empty() && !holds_cursor) {
                    if row.cells[columns - 1].flags.contains(Flags::WIDE_CHAR) {
                        row[Column(columns - 1)] = Cell::default();
                    }
                    rows.push_back(row);
                    break;
                }
                // Half a wide character does not stay.
                let mut kept = columns;
                if row.cells.len() >= columns && row.cells[columns - 1].flags.contains(Flags::WIDE_CHAR) {
                    let mut spacer = Cell::default();
                    spacer.flags.insert(Flags::LEADING_WIDE_CHAR_SPACER);
                    rest.insert(0, std::mem::replace(&mut row[Column(columns - 1)], spacer));
                    kept -= 1;
                }
                // Where one did not fit before, it may now.
                if rest.last().is_some_and(|last| last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)) {
                    rest.pop();
                    match rest.last_mut() {
                        Some(last) => last.flags.insert(Flags::WRAPLINE),
                        None => {
                            row.set_wraps(true);
                            rows.push_back(row);
                            break;
                        },
                    }
                }
                row.set_wraps(true);
                rows.push_back(row);

                let goes_on = rest.last().is_some_and(|last| last.flags.contains(Flags::WRAPLINE));
                if goes_on && below >= 1 && rest.len() < columns {
                    rest.last_mut().unwrap().flags.remove(Flags::WRAPLINE);
                    if below == self.below_cursor() && self.cursor.point.column.0 >= kept {
                        self.cursor.point.line += 1;
                        self.cursor.point.column -= kept;
                        with_cursor = true;
                    }
                    carried = rest;
                    break;
                }
                // One row more: what is above moves up, the cursor with it.
                let below_cursor = self.below_cursor();
                if below < below_cursor || (below == below_cursor && self.cursor.point.column.0 < kept) {
                    self.cursor.point.line -= 1;
                }
                if below == below_cursor && self.cursor.point.column.0 >= kept {
                    self.cursor.point.column -= kept;
                }
                row = Row::from(rest, columns);
                if below < self.offset {
                    self.offset += 1;
                }
            }
        }

        rows.drain(..rows.len().saturating_sub(self.max_history + self.lines));
        self.rows = rows;
        self.offset = self.offset.min(self.history_size());

        // It cannot follow its line into the history.
        self.cursor.point.line = self.cursor.point.line.max(Line(0));
        let last = self.last_column();
        if reflow && self.cursor.point.column.0 == columns && !self[Point::new(self.cursor.point.line, last)].flags.contains(Flags::WRAPLINE) {
            self.cursor.input_needs_wrap = true;
        }
        self.cursor.point.column = self.cursor.point.column.min(last);
        self.saved.point.column = self.saved.point.column.min(last);
    }
}

impl Index<Line> for Grid {
    type Output = Row;

    fn index(&self, line: Line) -> &Row {
        &self.rows[self.at(line.0)]
    }
}

impl IndexMut<Line> for Grid {
    fn index_mut(&mut self, line: Line) -> &mut Row {
        let at = self.at(line.0);
        &mut self.rows[at]
    }
}

impl Index<Point> for Grid {
    type Output = Cell;

    fn index(&self, point: Point) -> &Cell {
        &self[point.line][point.column]
    }
}

impl IndexMut<Point> for Grid {
    fn index_mut(&mut self, point: Point) -> &mut Cell {
        &mut self[point.line][point.column]
    }
}
