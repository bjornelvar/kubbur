//! Command blocks.
//!
//! Every cell drawn between "prompt start" and "command start" carries the
//! block's id, stored in the cell's hyperlink slot. Because the tag lives in the
//! grid, it follows the text through scrolling, reflow and scrollback eviction
//! without any bookkeeping. A block's output is simply everything between its
//! own tagged rows and the next block's.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Hyperlink};

const SCHEME: &str = "kubbur-block:";
/// Metadata kept per tab; far more than fits in the default scrollback.
const MAX_BLOCKS: usize = 20_000;

#[derive(Debug, Clone)]
pub struct Block {
    pub id: u64,
    pub command: Option<String>,
    pub started: Option<Instant>,
    pub duration: Option<Duration>,
    pub exit: Option<i32>,
}

impl Block {
    pub fn is_running(&self) -> bool {
        self.started.is_some() && self.duration.is_none()
    }

    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }
}

#[derive(Default)]
pub struct Blocks {
    list: VecDeque<Block>,
    next: u64,
}

impl Blocks {
    pub fn begin(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        self.list.push_back(Block { id, command: None, started: None, duration: None, exit: None });
        if self.list.len() > MAX_BLOCKS {
            self.list.pop_front();
        }
        id
    }

    pub fn start_command(&mut self, command: String) {
        if let Some(block) = self.list.back_mut() {
            block.command = Some(command);
            block.started = Some(Instant::now());
        }
    }

    pub fn finish_command(&mut self, exit: Option<i32>) {
        if let Some(block) = self.list.back_mut()
            && let Some(started) = block.started
            && block.duration.is_none()
        {
            block.duration = Some(started.elapsed());
            block.exit = exit;
        }
    }

    pub fn get(&self, id: u64) -> Option<&Block> {
        let first = self.list.front()?.id;
        self.list.get(usize::try_from(id.checked_sub(first)?).ok()?)
    }

    pub fn last(&self) -> Option<&Block> {
        self.list.back()
    }

    /// The shell is sitting at a prompt, so inserting text there is safe.
    pub fn at_prompt(&self) -> bool {
        self.last().is_some_and(|b| b.started.is_none())
    }
}

pub fn tag(id: u64) -> Hyperlink {
    Hyperlink::new(Some(id.to_string()), format!("{SCHEME}{id}"))
}

pub fn cell_tag(cell: &Cell) -> Option<u64> {
    cell.extra.as_ref()?;
    cell.hyperlink()?.uri().strip_prefix(SCHEME)?.parse().ok()
}

/// Block id of a prompt row, or None for output rows.
pub fn row_tag<T>(term: &Term<T>, line: Line) -> Option<u64> {
    let row = &term.grid()[line];
    // The first cell can be missing its tag when a prompt starts with a cursor move.
    cell_tag(&row[Column(0)]).or_else(|| cell_tag(&row[Column(1)]))
}

/// Which block a row belongs to.
pub fn block_at<T>(term: &Term<T>, line: Line) -> Option<u64> {
    let top = term.topmost_line().0;
    (top..=line.0).rev().find_map(|l| row_tag(term, Line(l)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// First prompt row.
    pub start: Line,
    /// First row after the prompt and command.
    pub output: Line,
    /// Last row of the block, inclusive.
    pub end: Line,
}

pub fn range<T>(term: &Term<T>, id: u64) -> Option<Range> {
    let mut end = term.bottommost_line();
    let (mut start, mut last_prompt) = (None, None);
    for l in (term.topmost_line().0..=end.0).rev() {
        match row_tag(term, Line(l)) {
            Some(t) if t > id => end = Line(l - 1),
            Some(t) if t == id => {
                last_prompt.get_or_insert(Line(l));
                start = Some(Line(l));
            },
            Some(_) => break,
            None => {},
        }
    }
    Some(Range { start: start?, output: last_prompt? + 1, end })
}

pub fn output_text<T>(term: &Term<T>, id: u64) -> Option<String> {
    let r = range(term, id)?;
    if r.output > r.end {
        return Some(String::new());
    }
    let text = term.bounds_to_string(
        Point::new(r.output, Column(0)),
        Point::new(r.end, term.last_column()),
    );
    Some(text.trim_end().to_string())
}

/// The nearest block that ran a command, before or after `from`.
pub fn neighbour<T>(term: &Term<T>, blocks: &Blocks, from: Option<u64>, back: bool) -> Option<u64> {
    let mut seen = Vec::new();
    for l in term.topmost_line().0..=term.bottommost_line().0 {
        if let Some(t) = row_tag(term, Line(l))
            && seen.last() != Some(&t)
            && blocks.get(t).is_some_and(|b| b.command.is_some())
        {
            seen.push(t);
        }
    }
    match (from, back) {
        (None, true) => seen.last().copied(),
        (None, false) => None,
        (Some(id), true) => seen.iter().rev().find(|t| **t < id).or(seen.first()).copied(),
        (Some(id), false) => seen.iter().find(|t| **t > id).copied(),
    }
}
