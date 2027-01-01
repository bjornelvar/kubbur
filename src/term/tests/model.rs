//! A second terminal, as simple as can be and slow, which has to agree with the real one on random
//! input. It knows characters of one cell, the 16 colours, and everything that moves, erases or
//! scrolls. Rows are taken out and put in, where the real one turns and swaps them.
//!
//!   KUBBUR_FUZZ_SEEDS=100000 cargo test agrees_with_a_simpler

use super::*;
use crate::session::fuzz::{Rng, seeds};

/// A character, its colour and its background, and whether its row goes on in the next. 9 is none.
type Plain = (char, u16, u16, bool);
const NONE: u16 = 9;
const BLANK: Plain = (' ', NONE, NONE, false);

#[derive(Clone)]
struct Place {
    row: usize,
    column: usize,
    /// Behind the last column.
    behind: bool,
    fg: u16,
    bg: u16,
}

const START: Place = Place { row: 0, column: 0, behind: false, fg: NONE, bg: NONE };

/// The screen that is not shown, with where its cursor was.
type Hidden = (Vec<Vec<Plain>>, Place);

struct Model {
    columns: usize,
    rows: Vec<Vec<Plain>>,
    history: Vec<Vec<Plain>>,
    max_history: usize,
    at: Place,
    /// Each screen has its own.
    saved: Place,
    other_saved: Place,
    /// First and last row that scroll.
    region: (usize, usize),
    stops: Vec<bool>,
    wraps: bool,
    inserts: bool,
    from_region: bool,
    /// While a full-screen program runs: the usual screen.
    usual: Option<Hidden>,
    last: Option<char>,
}

impl Model {
    fn new(columns: usize, rows: usize, max_history: usize) -> Self {
        Self {
            columns,
            rows: vec![vec![BLANK; columns]; rows],
            history: Vec::new(),
            max_history,
            at: START,
            saved: START,
            other_saved: START,
            region: (0, rows - 1),
            stops: (0..columns).map(|c| c % 8 == 0).collect(),
            wraps: true,
            inserts: false,
            from_region: false,
            usual: None,
            last: None,
        }
    }

    fn blank(&self) -> Plain {
        (' ', NONE, self.at.bg, false)
    }

    fn empty_row(&self) -> Vec<Plain> {
        vec![self.blank(); self.columns]
    }

    fn up(&mut self, from: usize, n: usize) {
        for _ in 0..n.min(self.region.1 - from + 1) {
            let row = self.rows.remove(from);
            self.rows.insert(self.region.1, self.empty_row());
            if from == 0 && self.usual.is_none() {
                self.history.push(row);
                if self.history.len() > self.max_history {
                    self.history.remove(0);
                }
            }
        }
    }

    fn down(&mut self, from: usize, n: usize) {
        for _ in 0..n.min(self.region.1 - from + 1) {
            self.rows.remove(self.region.1);
            self.rows.insert(from, self.empty_row());
        }
    }

    fn line_feed(&mut self) {
        if self.at.row == self.region.1 {
            self.up(self.region.0, 1);
        } else if self.at.row + 1 < self.rows.len() {
            self.at.row += 1;
        }
    }

    fn print(&mut self, c: char) {
        self.last = Some(c);
        if self.at.behind && self.wraps {
            self.line_feed_to_wrap();
        }
        let cell = (c, self.at.fg, self.at.bg, false);
        let (row, column) = (self.at.row, self.at.column);
        if self.inserts && column + 1 < self.columns {
            self.rows[row].insert(column, cell);
            self.rows[row].truncate(self.columns);
        } else {
            self.rows[row][column] = cell;
        }
        self.at.behind = column + 1 == self.columns;
        self.at.column = (column + 1).min(self.columns - 1);
    }

    fn line_feed_to_wrap(&mut self) {
        self.rows[self.at.row][self.at.column].3 = true;
        // Below the region too: there it stays in its row, or scrolls if that is the last one.
        self.line_feed();
        (self.at.column, self.at.behind) = (0, false);
    }

    fn go(&mut self, row: i64, column: i64) {
        let (first, last) = if self.from_region { self.region } else { (0, self.rows.len() - 1) };
        self.at.row = row.clamp(first as i64, last as i64) as usize;
        self.at.column = column.clamp(0, self.columns as i64 - 1) as usize;
        self.at.behind = false;
    }

    fn step(&mut self, rows: i64, columns: i64) {
        self.go(self.at.row as i64 + rows, self.at.column as i64 + columns);
    }

    fn tab(&mut self, n: usize, back: bool) {
        for _ in 0..n {
            let at = self.at.column;
            let stop = |c: &usize| self.stops[*c];
            self.at.column = if back { (0..at).rev().find(stop).unwrap_or(at) } else { (at + 1..self.columns).find(stop).unwrap_or(self.columns - 1) };
        }
        self.at.behind = false;
    }

    fn erase(&mut self, row: usize, columns: std::ops::Range<usize>) {
        let blank = self.blank();
        self.rows[row][columns].fill(blank);
    }

    fn do_this(&mut self, op: &Op) {
        let (row, column, columns, height) = (self.at.row, self.at.column, self.columns, self.rows.len());
        match *op {
            Op::Text(ref text) => text.chars().for_each(|c| self.print(c)),
            Op::Return => (self.at.column, self.at.behind) = (0, false),
            Op::LineFeed => self.line_feed(),
            Op::Backspace => {
                self.at.column = column.saturating_sub(1);
                self.at.behind = false;
            },
            Op::Tab if self.at.behind => {
                if self.wraps {
                    self.line_feed_to_wrap();
                }
            },
            Op::Tab => self.tab(1, false),
            Op::ReverseFeed => {
                if row == self.region.0 {
                    self.down(row, 1);
                } else {
                    self.at.row = row.saturating_sub(1);
                }
            },
            Op::Save => self.saved = self.at.clone(),
            Op::Restore => self.at = self.saved.clone(),
            Op::SetStop => self.stops[column] = true,
            Op::ClearStop => self.stops[column] = false,
            Op::ClearStops => self.stops.fill(false),
            Op::Csi(n, what) => {
                let count = n.max(1);
                match what {
                    'A' => self.step(-(count as i64), 0),
                    'B' => self.step(count as i64, 0),
                    'C' => (self.at.column, self.at.behind) = ((column + count).min(columns - 1), false),
                    'D' => (self.at.column, self.at.behind) = (column.saturating_sub(count), false),
                    'E' | 'F' => {
                        self.step(if what == 'E' { count as i64 } else { -(count as i64) }, 0);
                        self.at.column = 0;
                    },
                    'G' => self.go(row as i64, count as i64 - 1),
                    'd' => self.go(count as i64 - 1 + if self.from_region { self.region.0 as i64 } else { 0 }, column as i64),
                    'I' => self.tab(count, false),
                    'Z' => self.tab(count, true),
                    '@' => {
                        for _ in 0..count.min(columns - column) {
                            let blank = self.blank();
                            self.rows[row].insert(column, blank);
                            self.rows[row].pop();
                        }
                    },
                    'P' => {
                        for _ in 0..count.min(columns - column) {
                            self.rows[row].remove(column);
                            let blank = self.blank();
                            self.rows[row].push(blank);
                        }
                    },
                    'X' => self.erase(row, column..(column + count).min(columns)),
                    'K' => match n {
                        0 if self.at.behind => {},
                        0 => self.erase(row, column..columns),
                        1 => self.erase(row, 0..column + 1),
                        2 => self.erase(row, 0..columns),
                        _ => {},
                    },
                    'J' => match n {
                        0 => {
                            self.erase(row, column..columns);
                            (row + 1..height).for_each(|row| self.erase(row, 0..columns));
                        },
                        1 => {
                            self.erase(row, 0..column + 1);
                            (0..row).for_each(|row| self.erase(row, 0..columns));
                        },
                        2 => {
                            // What was there goes into the history, without the empty rows below it.
                            let used = self.rows.iter().rposition(|row| row.iter().any(|cell| *cell != BLANK)).map_or(0, |last| last + 1);
                            let region = std::mem::replace(&mut self.region, (0, height - 1));
                            if self.usual.is_none() {
                                self.up(0, used);
                            }
                            self.region = region;
                            (0..height).for_each(|row| self.erase(row, 0..columns));
                        },
                        3 if self.usual.is_none() => self.history.clear(),
                        _ => {},
                    },
                    'L' if (self.region.0..=self.region.1).contains(&row) => self.down(row, count),
                    'M' if (self.region.0..=self.region.1).contains(&row) => self.up(row, count),
                    'L' | 'M' => {},
                    'S' => self.up(self.region.0, count),
                    'T' => self.down(self.region.0, count),
                    'b' => {
                        if let Some(c) = self.last {
                            (0..count).for_each(|_| self.print(c));
                        }
                    },
                    _ => unreachable!("{what}"),
                }
            },
            Op::Goto(row, column) => self.go(row.max(1) as i64 - 1 + if self.from_region { self.region.0 as i64 } else { 0 }, column.max(1) as i64 - 1),
            Op::Region(top, bottom) => {
                let bottom = if bottom == 0 { height } else { bottom.min(height) };
                if top.max(1) < bottom {
                    self.region = (top.max(1) - 1, bottom - 1);
                    self.go(if self.from_region { self.region.0 as i64 } else { 0 }, 0);
                }
            },
            Op::Color(0) => (self.at.fg, self.at.bg) = (NONE, NONE),
            Op::Color(n @ 30..=37) => self.at.fg = n - 30,
            Op::Color(n) => self.at.bg = n - 40,
            Op::Mode(7, on) => self.wraps = on,
            Op::Mode(4, on) => self.inserts = on,
            Op::Mode(6, on) => {
                self.from_region = on;
                if on {
                    self.go(0, 0);
                }
            },
            Op::Mode(_, on) => match self.usual.take() {
                None if on => {
                    let empty = vec![vec![self.blank(); columns]; height];
                    self.usual = Some((std::mem::replace(&mut self.rows, empty), self.at.clone()));
                    self.saved = std::mem::replace(&mut self.other_saved, self.at.clone());
                },
                Some((rows, at)) if !on => {
                    (self.rows, self.at) = (rows, at);
                    std::mem::swap(&mut self.saved, &mut self.other_saved);
                },
                usual => self.usual = usual,
            },
            Op::Reset => *self = Self { last: self.last, ..Self::new(columns, height, self.max_history) },
        }
    }
}

#[derive(Debug)]
enum Op {
    Text(String),
    Return,
    LineFeed,
    Backspace,
    Tab,
    ReverseFeed,
    Save,
    Restore,
    SetStop,
    ClearStop,
    ClearStops,
    Csi(usize, char),
    Goto(usize, usize),
    Region(usize, usize),
    Color(u16),
    /// 4 to insert, 7 to wrap, 6 to count from the region, 1049 for the other screen.
    Mode(u16, bool),
    Reset,
}

impl Op {
    fn random(rng: &mut Rng) -> Self {
        let n = |rng: &mut Rng| [0, 1, 1, 2, 3, 5, 9, 40][rng.below(8)];
        match rng.below(40) {
            0..=11 => Op::Text((0..1 + rng.below(12)).map(|_| *rng.pick(&['a', 'b', 'c', 'X', ' ', 'þ', '─'])).collect()),
            12 | 13 => Op::Return,
            14..=16 => Op::LineFeed,
            17 => Op::Backspace,
            18 => Op::Tab,
            19 => Op::ReverseFeed,
            20 => [Op::Save, Op::Restore][rng.below(2)].copy(),
            21 => [Op::SetStop, Op::SetStop, Op::ClearStop, Op::ClearStops][rng.below(4)].copy(),
            22..=29 => Op::Csi(n(rng), *rng.pick(&['A', 'B', 'C', 'D', 'E', 'F', 'G', 'd', 'I', 'Z', '@', 'P', 'X', 'L', 'M', 'S', 'T', 'b', '@', 'P', 'X', 'L', 'M', 'S', 'T'])),
            30 | 31 => Op::Csi(rng.below(4), *rng.pick(&['J', 'K', 'K'])),
            32 | 33 => Op::Goto(rng.below(9), rng.below(14)),
            34 => Op::Region(rng.below(6), rng.below(8)),
            35 | 36 => Op::Color(*rng.pick(&[0, 0, 31, 32, 37, 41, 44])),
            37 | 38 => Op::Mode(*rng.pick(&[4, 4, 4, 6, 6, 7, 7, 1049]), rng.below(2) == 0),
            _ if rng.below(6) == 0 => Op::Reset,
            _ => Op::Mode(1049, false),
        }
    }

    /// For those without anything in them.
    fn copy(&self) -> Self {
        match self {
            Op::Save => Op::Save,
            Op::Restore => Op::Restore,
            Op::SetStop => Op::SetStop,
            Op::ClearStop => Op::ClearStop,
            _ => Op::ClearStops,
        }
    }

    fn bytes(&self) -> String {
        match self {
            Op::Text(text) => text.clone(),
            Op::Return => "\r".into(),
            Op::LineFeed => "\n".into(),
            Op::Backspace => "\x08".into(),
            Op::Tab => "\t".into(),
            Op::ReverseFeed => "\x1bM".into(),
            Op::Save => "\x1b7".into(),
            Op::Restore => "\x1b8".into(),
            Op::SetStop => "\x1bH".into(),
            Op::ClearStop => "\x1b[g".into(),
            Op::ClearStops => "\x1b[3g".into(),
            Op::Csi(n, what) => format!("\x1b[{n}{what}"),
            Op::Goto(row, column) => format!("\x1b[{row};{column}H"),
            Op::Region(top, bottom) => format!("\x1b[{top};{bottom}r"),
            Op::Color(n) => format!("\x1b[{n}m"),
            Op::Mode(4, on) => format!("\x1b[4{}", if *on { 'h' } else { 'l' }),
            Op::Mode(mode, on) => format!("\x1b[?{mode}{}", if *on { 'h' } else { 'l' }),
            Op::Reset => "\x1bc".into(),
        }
    }
}

/// The real one's cells in the model's words. A tab counts as the space it looks like.
fn plain(cell: &Cell) -> Plain {
    let number = |color: Color| match color {
        Color::Index(n @ 0..8) => n,
        Color::TEXT | Color::GROUND => NONE,
        other => panic!("{other:?}"),
    };
    (if cell.c == '\t' { ' ' } else { cell.c }, number(cell.fg), number(cell.bg), cell.flags.contains(Flags::WRAPLINE))
}

fn picture(rows: &[Vec<Plain>]) -> String {
    rows.iter().map(|row| format!("  |{}|\n", row.iter().map(|cell| cell.0).collect::<String>())).collect()
}

/// The first cell that is not the same, for when only the colours differ.
fn difference(is: &[Vec<Plain>], should: &[Vec<Plain>]) -> String {
    let rows = is.iter().zip(should).enumerate();
    let cell = rows.flat_map(|(row, (is, should))| is.iter().zip(should).enumerate().map(move |(column, pair)| (row, column, pair))).find(|(_, _, (is, should))| is != should);
    format!("{} rows, should be {}; {cell:?}", is.len(), should.len())
}

#[test]
fn agrees_with_a_simpler_terminal() {
    for seed in 0..seeds(400) {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..4).for_each(|_| _ = rng.next());
        let (columns, rows, history) = (2 + rng.below(12), 2 + rng.below(6), [0, 3, 50][rng.below(3)]);
        let mut model = Model::new(columns, rows, history);
        let mut term = Term::new(Size { columns, rows }, history, String::new());
        let mut parser = Processor::new();
        let mut done = String::new();
        for _ in 0..150 {
            let op = Op::random(&mut rng);
            model.do_this(&op);
            parser.advance(&mut term, op.bytes().as_bytes());
            done += &op.bytes();
            let grid = term.grid();
            let real = |lines: std::ops::Range<i32>| lines.map(|line| grid[Line(line)].cells().iter().map(plain).collect()).collect::<Vec<Vec<Plain>>>();
            let (past, now) = (real(grid.topmost_line().0..0), real(0..rows as i32));
            let point = grid.cursor.point;
            let places = ((point.line.0 as usize, point.column.0, grid.cursor.input_needs_wrap), (model.at.row, model.at.column, model.at.behind));
            let history_same = model.usual.is_some() || past == model.history;
            assert!(
                now == model.rows && history_same && places.0 == places.1,
                "seed {seed}, {columns} by {rows}, after {op:?}: cursor {:?}, should be {:?}\nis\n{}should be\n{}history is\n{}should be\n{}screen: {}\nhistory: {}\ninput: {done:?}",
                places.0, places.1, picture(&now), picture(&model.rows), picture(&past), picture(&model.history),
                difference(&now, &model.rows), difference(&past, &model.history),
            );
        }
    }
}
