//! The terminal itself: what programs have written, and what they have asked for.
//!
//! How it behaves follows `alacritty_terminal`, which this replaced.

pub mod grid;
pub mod parser;
pub mod select;
mod width;

use std::ops::Range;
use std::sync::Arc;

use crate::config::Rgb;
use grid::{Cell, Column, Flags, Grid, Line, Point, Scroll};
use select::{Selection, SelectionType};
pub use width::width;

/// What ends a word that is double-clicked.
pub const SEPARATORS: &str = ",│`|:\"' ()[]{}<>\t";
const TAB_WIDTH: usize = 8;
/// Titles a program can put aside, and events kept until someone takes them: beyond these the
/// oldest title and the newest events are dropped.
const MAX_TITLES: usize = 4096;
const MAX_EVENTS: usize = 20_000;

crate::flags::flags! {
    TermMode: u16 {
        SHOW_CURSOR = 1,
        APP_CURSOR = 1 << 1,
        MOUSE_REPORT_CLICK = 1 << 2,
        MOUSE_DRAG = 1 << 3,
        MOUSE_MOTION = 1 << 4,
        /// Any of those.
        MOUSE_MODE = 7 << 2,
        SGR_MOUSE = 1 << 5,
        BRACKETED_PASTE = 1 << 6,
        FOCUS_IN_OUT = 1 << 7,
        ALT_SCREEN = 1 << 8,
        /// The wheel sends arrow keys on the alternate screen.
        ALTERNATE_SCROLL = 1 << 9,
        LINE_WRAP = 1 << 10,
        /// Lines are counted from the top of the scroll region.
        ORIGIN = 1 << 11,
        INSERT = 1 << 12,
    }
}

const DEFAULT_MODE: TermMode = TermMode(TermMode::SHOW_CURSOR.0 | TermMode::LINE_WRAP.0 | TermMode::ALTERNATE_SCROLL.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    pub columns: usize,
    pub rows: usize,
}

/// What a program wants from whoever runs the terminal.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// Goes back to the program.
    Reply(String),
    Copy(String),
    /// What a colour is, to be answered with `ESC ] name ; rgb:... end`.
    Color { index: usize, name: String, end: &'static str },
    /// How large the text area is in pixels.
    PixelSize,
    Bell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Beam,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorStyle {
    pub shape: CursorShape,
    pub blinking: bool,
}

/// What to clear, seen from the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erase {
    Before,
    After,
    All,
}

pub struct Term {
    grid: Grid,
    /// The alternate screen, or the usual one while that is shown.
    other: Grid,
    mode: TermMode,
    /// The lines that scroll.
    region: Range<i32>,
    tabs: Vec<bool>,
    /// Which of the cursor's character sets is used.
    charset: usize,
    /// Colours the program has set, by the numbers in `grid.rs`.
    pub colors: Box<[Option<Rgb>; grid::CURSOR + 1]>,
    /// As far as the program has said.
    pub cursor_style: Option<CursorStyle>,
    pub title: Option<String>,
    titles: Vec<Option<String>>,
    pub selection: Option<Selection>,
    separators: String,
    events: Vec<Event>,
}

impl Term {
    pub fn new(size: Size, scrollback: usize, separators: String) -> Self {
        let Size { columns, rows } = at_least(size);
        Self {
            grid: Grid::new(columns, rows, scrollback),
            other: Grid::new(columns, rows, 0),
            mode: DEFAULT_MODE,
            region: 0..rows as i32,
            tabs: tab_stops(columns),
            charset: 0,
            colors: Box::new([None; _]),
            cursor_style: None,
            title: None,
            titles: Vec::new(),
            selection: None,
            separators,
            events: Vec::new(),
        }
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    pub fn grid_mut(&mut self) -> &mut Grid {
        &mut self.grid
    }

    pub fn mode(&self) -> TermMode {
        self.mode
    }

    pub fn columns(&self) -> usize {
        self.grid.columns()
    }

    pub fn screen_lines(&self) -> usize {
        self.grid.screen_lines()
    }

    pub fn topmost_line(&self) -> Line {
        self.grid.topmost_line()
    }

    pub fn bottommost_line(&self) -> Line {
        self.grid.bottommost_line()
    }

    pub fn last_column(&self) -> Column {
        self.grid.last_column()
    }

    /// Where to draw the cursor, and as what if at all.
    pub fn cursor(&self) -> (Point, Option<CursorShape>) {
        let mut point = self.grid.cursor.point;
        if self.grid[point].flags.contains(Flags::WIDE_CHAR_SPACER) {
            point.column -= 1;
        }
        let shape = self.cursor_style.unwrap_or_default().shape;
        (point, self.mode.contains(TermMode::SHOW_CURSOR).then_some(shape))
    }

    /// What has come up since the last time.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn send(&mut self, event: Event) {
        if self.events.len() < MAX_EVENTS {
            self.events.push(event);
        }
    }

    fn reply(&mut self, text: String) {
        self.send(Event::Reply(text));
    }

    pub fn resize(&mut self, size: Size) {
        let Size { columns, rows } = at_least(size);
        let (old_columns, old_rows) = (self.columns(), self.screen_lines());
        if (columns, rows) == (old_columns, old_rows) {
            return;
        }
        // How far the text will move down.
        let up = (rows as i32 - self.grid.cursor.point.line.0 - 1).min(0);
        let down = (rows as i32 - old_rows as i32).max(up).min(self.grid.history_size() as i32);

        // The alternate screen is drawn anew by its program.
        let alt = self.mode.contains(TermMode::ALT_SCREEN);
        self.grid.resize(!alt, columns, rows);
        self.other.resize(alt, columns, rows);

        if columns != old_columns {
            self.selection = None;
            self.tabs.truncate(columns);
            self.tabs.extend((self.tabs.len()..columns).map(|c| c % TAB_WIDTH == 0));
        } else {
            self.move_selection(0..rows.max(old_rows) as i32, -down);
        }
        self.region = 0..rows as i32;
    }

    fn move_selection(&mut self, lines: Range<i32>, up: i32) {
        let (column, line) = (self.last_column(), self.bottommost_line());
        self.selection = self.selection.take().and_then(|s| s.scrolled(lines.start, lines.end, up, column, line));
    }

    /// Drops the selection if what is in these lines, both included, has changed.
    fn unselect(&mut self, first: i32, last: i32) {
        self.selection.take_if(|s| s.touches(first, last));
    }

    pub fn scroll_display(&mut self, scroll: Scroll) {
        self.grid.scroll_display(scroll);
    }

    /// Brings a line into view.
    pub fn scroll_to(&mut self, line: Line) {
        let row = line.0 + self.grid.display_offset() as i32;
        let below = row - self.bottommost_line().0;
        if row < 0 {
            self.scroll_display(Scroll::Delta(-row));
        } else if below > 0 {
            self.scroll_display(Scroll::Delta(-below));
        }
    }

    // Copying.

    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        let range = selection.range(self)?;
        let mut text = self.text(range.start, range.end);
        if selection.kind == SelectionType::Lines {
            text.push('\n');
        }
        Some(text)
    }

    /// From one cell to another, both included. Lines that go on in the next row are joined.
    pub fn text(&self, start: Point, end: Point) -> String {
        let mut text = String::new();
        for line in start.line.0..=end.line.0 {
            let row = &self.grid[Line(line)];
            let mut from = if line == start.line.0 { start.column.0 } else { 0 };
            let to = if line == end.line.0 { end.column.0 + 1 } else { self.columns() };
            // The second half of a wide character stands for all of it.
            if row[Column(from)].flags.contains(Flags::WIDE_CHAR_SPACER) {
                from -= 1;
            }
            let length = row.length().min(to);
            // What a tab has skipped is not text of its own.
            let mut in_tab = false;
            for (column, cell) in row.cells().iter().enumerate().take(length).skip(from) {
                in_tab &= !self.tabs[column] && cell.c == ' ';
                if in_tab || cell.flags.intersects(Flags::SPACERS) {
                    continue;
                }
                in_tab = cell.c == '\t';
                text.push(cell.c);
                text.extend(cell.marks());
            }
            if to >= self.columns() && !(length == self.columns() && row.wraps()) {
                text.push('\n');
            }
        }
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    // Printing.

    /// A character at the cursor.
    pub fn input(&mut self, c: char) {
        let Some(width) = width(c) else { return };
        let columns = self.columns();
        if width == 0 {
            // It goes on top of the one before.
            let mut point = self.grid.cursor.point;
            if !self.grid.cursor.input_needs_wrap {
                point.column.0 = point.column.0.saturating_sub(1);
            }
            if self.grid[point].flags.contains(Flags::WIDE_CHAR_SPACER) {
                point.column -= 1;
            }
            // Text that piles up any number of them is no reason to use up the memory.
            if self.grid[point].marks().len() < 32 {
                self.grid[point].edit_extra(|extra| extra.marks.push(c));
            }
            return;
        }

        if self.grid.cursor.input_needs_wrap {
            self.wrap();
        }
        let Point { line, column } = self.grid.cursor.point;
        if self.mode.contains(TermMode::INSERT) && column.0 + width < columns {
            self.cut_wide(line, column.0);
            self.cut_wide(line, columns - width);
            self.grid[line].cells_mut(columns)[column.0..].rotate_right(width);
        }

        if width == 1 {
            let c = if self.grid.cursor.drawing[self.charset] { drawing(c) } else { c };
            self.put(c, Flags::empty());
        } else {
            if column.0 + 1 >= columns {
                if !self.mode.contains(TermMode::LINE_WRAP) {
                    self.grid.cursor.input_needs_wrap = true;
                    return;
                }
                // It does not fit: leave the last cell and go on in the next row.
                self.put(' ', Flags::LEADING_WIDE_CHAR_SPACER);
                self.wrap();
            }
            self.put(c, Flags::WIDE_CHAR);
            self.grid.cursor.point.column += 1;
            self.put(' ', Flags::WIDE_CHAR_SPACER);
        }
        self.advance(1);
    }

    /// The same for many at once that are all from space to `~`.
    fn print_ascii(&mut self, mut text: &[u8]) {
        if self.mode.contains(TermMode::INSERT) || self.grid.cursor.drawing[self.charset] {
            return text.iter().for_each(|b| self.input(*b as char));
        }
        while !text.is_empty() {
            if self.grid.cursor.input_needs_wrap {
                self.wrap();
            }
            let Point { line, column } = self.grid.cursor.point;
            let (now, rest) = text.split_at(text.len().min(self.columns() - column.0));
            let end = column.0 + now.len();
            self.uncover(line, column.0, end);
            let template = &self.grid.cursor.template;
            let (fg, bg, flags, extra) = (template.fg, template.bg, template.flags, template.extra.clone());
            for (cell, c) in self.grid[line].cells_mut(end)[column.0..].iter_mut().zip(now) {
                *cell = Cell { c: *c as char, fg, bg, flags, extra: extra.clone() };
            }
            self.advance(now.len());
            text = rest;
        }
    }

    fn advance(&mut self, n: usize) {
        let last = self.last_column();
        let cursor = &mut self.grid.cursor;
        cursor.input_needs_wrap = cursor.point.column + n > last;
        cursor.point.column = (cursor.point.column + n).min(last);
    }

    fn wrap(&mut self) {
        if !self.mode.contains(TermMode::LINE_WRAP) {
            return;
        }
        self.grid.cursor_cell().flags.insert(Flags::WRAPLINE);
        if self.grid.cursor.point.line.0 + 1 >= self.region.end {
            self.linefeed();
        } else {
            self.grid.cursor.point.line += 1;
        }
        self.carriage_return();
    }

    fn put(&mut self, c: char, flags: Flags) {
        let Point { line, column } = self.grid.cursor.point;
        // Its first half was just written.
        if !flags.contains(Flags::WIDE_CHAR_SPACER) {
            self.uncover(line, column.0, column.0 + 1 + flags.contains(Flags::WIDE_CHAR) as usize);
        }
        let mut cell = self.grid.cursor.template.clone();
        cell.c = c;
        cell.flags.insert(flags);
        *self.grid.cursor_cell() = cell;
    }

    /// For writing over the cells from `start` up to `end`.
    fn uncover(&mut self, line: Line, start: usize, end: usize) {
        // The row above ends in an empty cell because a wide character did not fit there.
        if start <= 1 && line > self.topmost_line() && self.grid[line][Column(0)].flags.contains(Flags::WIDE_CHAR) {
            let last = self.last_column();
            if self.grid[line - 1][last].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                self.grid[line - 1][last].flags.remove(Flags::LEADING_WIDE_CHAR_SPACER);
            }
        }
        self.cut_wide(line, start);
        self.cut_wide(line, end);
    }

    /// Something is about to happen to the cells on one side of `column` only. A wide character
    /// there would be left with half of it, so it goes.
    fn cut_wide(&mut self, line: Line, column: usize) {
        if column == 0 || column >= self.columns() || !self.grid[line][Column(column)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            return;
        }
        for cell in &mut self.grid[line].cells_mut(column + 1)[column - 1..] {
            cell.c = ' ';
            cell.flags.remove(Flags::WIDE);
            cell.edit_extra(|extra| extra.marks.clear());
        }
    }

    fn put_tab(&mut self) {
        // After the last column it is the same as the end of the line.
        if self.grid.cursor.input_needs_wrap {
            return self.wrap();
        }
        let cell = self.grid.cursor_cell();
        // So that it is a tab when copied.
        if cell.c == ' ' && !cell.flags.intersects(Flags::SPACERS) {
            cell.c = '\t';
        }
        self.move_tabs(1, true);
    }

    // Moving the cursor.

    /// To a line of the screen, or of the scroll region if the program counts from there.
    pub fn goto(&mut self, line: i32, column: usize) {
        let top = if self.mode.contains(TermMode::ORIGIN) { self.region.start } else { 0 };
        self.place(line.saturating_add(top), column);
    }

    fn place(&mut self, line: i32, column: usize) {
        let lines = if self.mode.contains(TermMode::ORIGIN) { self.region.clone() } else { 0..self.screen_lines() as i32 };
        let point = Point::new(Line(line.clamp(lines.start, lines.end - 1)), Column(column).min(self.last_column()));
        self.grid.cursor.point = point;
        self.grid.cursor.input_needs_wrap = false;
    }

    pub fn goto_col(&mut self, column: usize) {
        self.place(self.grid.cursor.point.line.0, column);
    }

    fn move_lines(&mut self, n: i32) {
        let Point { line, column } = self.grid.cursor.point;
        self.place(line.0 + n, column.0);
    }

    fn move_forward(&mut self, n: usize) {
        self.grid.cursor.point.column = (self.grid.cursor.point.column + n).min(self.last_column());
        self.grid.cursor.input_needs_wrap = false;
    }

    fn move_backward(&mut self, n: usize) {
        let column = &mut self.grid.cursor.point.column.0;
        *column = column.saturating_sub(n);
        self.grid.cursor.input_needs_wrap = false;
    }

    fn backspace(&mut self) {
        self.move_backward(1);
    }

    pub fn carriage_return(&mut self) {
        self.grid.cursor.point.column = Column(0);
        self.grid.cursor.input_needs_wrap = false;
    }

    pub fn linefeed(&mut self) {
        let next = self.grid.cursor.point.line + 1;
        if next.0 == self.region.end {
            self.scroll_up(1);
        } else if next <= self.bottommost_line() {
            self.grid.cursor.point.line = next;
        }
    }

    fn reverse_index(&mut self) {
        let line = &mut self.grid.cursor.point.line;
        if line.0 == self.region.start {
            self.scroll_down(1);
        } else {
            line.0 = (line.0 - 1).max(0);
        }
    }

    fn move_tabs(&mut self, n: u16, forward: bool) {
        self.grid.cursor.input_needs_wrap = false;
        for _ in 0..n {
            let at = self.grid.cursor.point.column.0;
            let to = match forward {
                true => (at + 1..self.columns()).find(|c| self.tabs[*c]).unwrap_or(self.last_column().0),
                false => (0..at).rev().find(|c| self.tabs[*c]).unwrap_or(at),
            };
            if to == at {
                break;
            }
            self.grid.cursor.point.column.0 = to;
        }
    }

    fn set_tab(&mut self, on: bool) {
        self.tabs[self.grid.cursor.point.column.0] = on;
    }

    fn clear_tabs(&mut self) {
        self.tabs.fill(false);
    }

    fn reset_tabs(&mut self) {
        self.tabs = tab_stops(self.columns());
    }

    fn save_cursor(&mut self) {
        self.grid.saved = self.grid.cursor.clone();
    }

    fn restore_cursor(&mut self) {
        self.grid.cursor = self.grid.saved.clone();
    }

    // Changing what is there.

    fn insert_blank(&mut self, n: usize) {
        let (Point { line, column }, columns) = (self.grid.cursor.point, self.columns());
        let n = n.min(columns - column.0);
        self.cut_wide(line, column.0);
        self.cut_wide(line, columns - n);
        self.grid[line].cells_mut(columns)[column.0..].rotate_right(n);
        self.blank(line, column.0, column.0 + n);
    }

    fn delete_chars(&mut self, n: usize) {
        let (Point { line, column }, columns) = (self.grid.cursor.point, self.columns());
        let n = n.min(columns - column.0);
        self.cut_wide(line, column.0);
        self.cut_wide(line, column.0 + n);
        self.grid[line].cells_mut(columns)[column.0..].rotate_left(n);
        self.blank(line, columns - n, columns);
    }

    fn erase_chars(&mut self, n: usize) {
        let Point { line, column } = self.grid.cursor.point;
        self.blank(line, column.0, (column.0 + n).min(self.columns()));
    }

    fn blank(&mut self, line: Line, start: usize, end: usize) {
        self.cut_wide(line, start);
        self.cut_wide(line, end);
        let blank = Cell::blank(self.grid.cursor.template.bg);
        self.grid[line].cells_mut(end)[start..].fill(blank);
    }

    fn clear_line(&mut self, what: Erase) {
        let Point { line, column } = self.grid.cursor.point;
        match what {
            // The cursor is past the last column.
            Erase::After if self.grid.cursor.input_needs_wrap => return,
            Erase::After => self.blank(line, column.0, self.columns()),
            Erase::Before => self.blank(line, 0, column.0 + 1),
            Erase::All => self.blank(line, 0, self.columns()),
        }
        self.unselect(line.0, line.0);
    }

    fn clear_screen(&mut self, what: Erase) {
        let (Point { line, column }, lines) = (self.grid.cursor.point, self.screen_lines() as i32);
        match what {
            Erase::Before => {
                self.grid.clear_rows(0..line.0);
                self.blank(line, 0, column.0 + 1);
                self.unselect(0, line.0);
            },
            Erase::After => {
                self.blank(line, column.0, self.columns());
                self.grid.clear_rows(line.0 + 1..lines);
                self.unselect(line.0, lines - 1);
            },
            Erase::All => {
                match self.mode.contains(TermMode::ALT_SCREEN) {
                    true => self.grid.clear_rows(0..lines),
                    false => self.grid.clear_viewport(),
                }
                self.selection = None;
            },
        }
    }

    pub fn clear_history(&mut self) {
        if self.grid.history_size() > 0 {
            self.grid.clear_history();
            self.unselect(i32::MIN, -1);
        }
    }

    /// The test picture for adjusting a screen.
    fn fill_with_e(&mut self) {
        let columns = self.columns();
        for line in 0..self.screen_lines() as i32 {
            self.grid[Line(line)].cells_mut(columns).fill(Cell { c: 'E', ..Cell::default() });
        }
    }

    fn scroll_up(&mut self, n: usize) {
        self.scroll_up_from(self.region.start, n);
    }

    fn scroll_down(&mut self, n: usize) {
        self.scroll_down_from(self.region.start, n);
    }

    fn insert_lines(&mut self, n: usize) {
        if self.region.contains(&self.grid.cursor.point.line.0) {
            self.scroll_down_from(self.grid.cursor.point.line.0, n);
        }
    }

    pub fn delete_lines(&mut self, n: usize) {
        if self.region.contains(&self.grid.cursor.point.line.0) {
            self.scroll_up_from(self.grid.cursor.point.line.0, n);
        }
    }

    fn scroll_up_from(&mut self, top: i32, n: usize) {
        let (lines, n) = (top..self.region.end, n.min((self.region.end - top) as usize));
        self.move_selection(lines.clone(), n as i32);
        self.grid.scroll_up(lines.start, lines.end, n);
    }

    fn scroll_down_from(&mut self, top: i32, n: usize) {
        let (lines, n) = (top..self.region.end, n.min((self.region.end - top) as usize));
        self.move_selection(lines.clone(), -(n as i32));
        self.grid.scroll_down(lines.start, lines.end, n);
    }

    // Settings.

    /// Lines counted from 1, both included.
    fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        let bottom = bottom.min(self.screen_lines());
        if top < bottom {
            self.region = top as i32 - 1..bottom as i32;
            self.goto(0, 0);
        }
    }

    fn use_charset(&mut self, set: usize) {
        self.charset = set;
    }

    fn set_charset(&mut self, set: usize, drawing: bool) {
        self.grid.cursor.drawing[set] = drawing;
    }

    /// What is printed from now on is a link.
    fn set_link(&mut self, link: Option<Arc<str>>) {
        self.grid.cursor.template.edit_extra(|extra| extra.link = link);
    }

    /// What is printed from now on belongs to this part of a command block.
    pub fn set_tag(&mut self, tag: Option<(u64, u32)>) {
        self.grid.cursor.template.edit_extra(|extra| extra.tag = tag);
    }

    fn push_title(&mut self) {
        if self.titles.len() == MAX_TITLES {
            self.titles.remove(0);
        }
        self.titles.push(self.title.clone());
    }

    fn pop_title(&mut self) {
        if let Some(title) = self.titles.pop() {
            self.title = title;
        }
    }

    fn set_mode(&mut self, mode: TermMode, on: bool) {
        self.mode.set(mode, on);
    }

    /// `CSI ? mode h` and `l`.
    fn set_private_mode(&mut self, mode: u16, on: bool) {
        match mode {
            // 132 columns or 80: the window stays as it is, but it clears the screen too.
            3 => {
                self.set_scroll_region(1, usize::MAX);
                self.grid.clear_rows(0..self.screen_lines() as i32);
            },
            12 => self.cursor_style.get_or_insert_default().blinking = on,
            1049 => {
                if on != self.mode.contains(TermMode::ALT_SCREEN) {
                    self.swap_screens();
                }
            },
            _ => {
                let Some(flag) = private_mode(mode) else { return };
                // One takes the place of another.
                if on && TermMode::MOUSE_MODE.contains(flag) {
                    self.mode.remove(TermMode::MOUSE_MODE);
                }
                self.mode.set(flag, on);
                if on && flag == TermMode::ORIGIN {
                    self.goto(0, 0);
                }
            },
        }
    }

    /// For a program that asks: 1 is on, 2 is off and 0 is that there is no such mode.
    fn private_mode_state(&self, mode: u16) -> u8 {
        let on = match mode {
            12 => self.cursor_style.unwrap_or_default().blinking,
            1049 => self.mode.contains(TermMode::ALT_SCREEN),
            2026 => false,
            _ => match private_mode(mode) {
                Some(flag) => self.mode.contains(flag),
                None => return 0,
            },
        };
        2 - on as u8
    }

    fn swap_screens(&mut self) {
        if !self.mode.contains(TermMode::ALT_SCREEN) {
            self.other.cursor = self.grid.cursor.clone();
            self.save_cursor();
            self.other.clear_rows(0..self.screen_lines() as i32);
        }
        std::mem::swap(&mut self.grid, &mut self.other);
        self.mode.set(TermMode::ALT_SCREEN, !self.mode.contains(TermMode::ALT_SCREEN));
        self.selection = None;
    }

    fn reset(&mut self) {
        if self.mode.contains(TermMode::ALT_SCREEN) {
            std::mem::swap(&mut self.grid, &mut self.other);
        }
        self.grid.reset();
        self.other.reset();
        self.mode = DEFAULT_MODE;
        self.region = 0..self.screen_lines() as i32;
        self.charset = 0;
        self.cursor_style = None;
        self.title = None;
        self.titles.clear();
        self.colors.fill(None);
        self.selection = None;
        self.reset_tabs();
    }
}

/// A wide character needs two columns.
fn at_least(size: Size) -> Size {
    Size { columns: size.columns.max(2), rows: size.rows.max(1) }
}

fn tab_stops(columns: usize) -> Vec<bool> {
    (0..columns).map(|c| c % TAB_WIDTH == 0).collect()
}

fn private_mode(mode: u16) -> Option<TermMode> {
    Some(match mode {
        1 => TermMode::APP_CURSOR,
        6 => TermMode::ORIGIN,
        7 => TermMode::LINE_WRAP,
        25 => TermMode::SHOW_CURSOR,
        1000 => TermMode::MOUSE_REPORT_CLICK,
        1002 => TermMode::MOUSE_DRAG,
        1003 => TermMode::MOUSE_MOTION,
        1004 => TermMode::FOCUS_IN_OUT,
        1006 => TermMode::SGR_MOUSE,
        1007 => TermMode::ALTERNATE_SCROLL,
        2004 => TermMode::BRACKETED_PASTE,
        _ => return None,
    })
}

/// Lines and symbols in place of small letters, for programs that draw boxes with them.
fn drawing(c: char) -> char {
    const DRAWING: [char; 31] = [
        '◆', '▒', '\u{2409}', '\u{240c}', '\u{240d}', '\u{240a}', '°', '±', '\u{2424}', '\u{240b}', '┘', '┐', '┌', '└', '┼',
        '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
    ];
    match c {
        '_' => ' ',
        '`'..='~' => DRAWING[c as usize - '`' as usize],
        _ => c,
    }
}

#[cfg(test)]
mod tests;
