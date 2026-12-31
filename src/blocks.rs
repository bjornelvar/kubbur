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
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};

use crate::osc::Source;

/// Starts with a control character, which the parser drops from an OSC 8 link, so
/// no program can produce a tag by printing one.
const SCHEME: &str = "\u{1}kubbur-block:";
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
    /// The command (ssh, usually) whose own shell the newer blocks belong to.
    parent: Option<u64>,
    /// How that shell describes itself.
    remote: Option<String>,
    local_seen: bool,
}

impl Blocks {
    pub fn begin(&mut self, source: Source) -> u64 {
        match source {
            Source::Local => {
                // A command still running when our own shell draws a prompt means the
                // shell was replaced (`exec zsh`) and will never report its end.
                if let Some(id) = self.last().filter(|b| b.is_running()).map(|b| b.id) {
                    self.finish(id, None);
                }
                (self.parent, self.remote) = (None, None);
                self.local_seen = true;
            },
            Source::Nested(name) => {
                self.parent = self.parent.or(self.last().filter(|b| b.is_running()).map(|b| b.id));
                self.remote = name;
            },
        }
        let id = self.next;
        self.next += 1;
        self.list.push_back(Block { id, command: None, started: None, duration: None, exit: None });
        if self.list.len() > MAX_BLOCKS {
            self.list.pop_front();
        }
        id
    }

    pub fn start_command(&mut self, command: String) {
        if let Some(block) = self.list.back_mut().filter(|b| b.started.is_none()) {
            block.command = Some(command);
            block.started = Some(Instant::now());
        }
    }

    /// Returns the block that just ended, unless it was the session itself (see below).
    pub fn finish_command(&mut self, exit: Option<i32>, source: Source) -> Option<u64> {
        let last = self.next.wrapping_sub(1);
        match self.parent {
            // The nested shell is gone, and with it whatever it was running ("exit", say).
            // Nobody needs telling that a shell they were just typing into ended.
            Some(parent) if source == Source::Local => {
                self.finish(last, None);
                self.finish(parent, exit);
                (self.parent, self.remote) = (None, None);
                None
            },
            Some(_) => self.finish(last, exit),
            None if source == Source::Local => self.finish(last, exit),
            // A shell reporting status before its first prompt has not run anything yet;
            // without our own integration, though, this is the only shell there is.
            None if self.local_seen => None,
            None => self.finish(last, exit),
        }
    }

    fn finish(&mut self, id: u64, exit: Option<i32>) -> Option<u64> {
        let block = self.get_mut(id)?;
        let started = block.started?;
        if block.duration.is_some() {
            return None;
        }
        block.duration = Some(started.elapsed());
        block.exit = exit;
        Some(id)
    }

    /// The running command whose shell we are inside of, such as `ssh pi`.
    pub fn parent(&self) -> Option<&Block> {
        self.get(self.parent?)
    }

    /// The shell whose prompt this is, if it runs our integration.
    pub fn shell(&self) -> Option<&str> {
        match (&self.remote, self.parent) {
            (Some(name), _) => name.rsplit('/').next(),
            (None, None) if self.local_seen => Some("zsh"),
            _ => None,
        }
    }

    /// "Linux/bash" when inside a shell on another machine that told us so.
    pub fn remote(&self) -> Option<&str> {
        self.remote.as_deref()
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Block> {
        let first = self.list.front()?.id;
        self.list.get_mut(usize::try_from(id.checked_sub(first)?).ok()?)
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

/// `part` is 0 for the prompt itself. What is typed after it counts up from 1,
/// once per time the prompt is drawn, so stale copies can be told apart.
pub fn tag(id: u64, part: u32) -> Hyperlink {
    Hyperlink::new(Some(id.to_string()), format!("{SCHEME}{id}:{part}"))
}

fn cell_part(cell: &Cell) -> Option<(u64, u32)> {
    cell.extra.as_ref()?;
    let link = cell.hyperlink()?;
    let (id, part) = link.uri().strip_prefix(SCHEME)?.split_once(':')?;
    Some((id.parse().ok()?, part.parse().ok()?))
}

pub fn cell_tag(cell: &Cell) -> Option<u64> {
    cell_part(cell).map(|(id, _)| id)
}

/// The command as it appears on screen, for shells that don't report it.
pub fn typed_text<T>(term: &Term<T>, id: u64, part: u32) -> String {
    let mut lines: Vec<String> = Vec::new();
    let top = term.topmost_line().0;
    for l in (top..=term.grid().cursor.point.line.0).rev() {
        let row = &term.grid()[Line(l)];
        let cells = (0..term.columns()).map(|c| &row[Column(c)]).filter(|c| cell_part(c) == Some((id, part)));
        let text: String =
            cells.filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER)).map(|c| c.c).collect();
        if text.is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        if row[term.last_column()].flags.contains(Flags::WRAPLINE) && !lines.is_empty() {
            lines[0].insert_str(0, &text);
        } else {
            lines.insert(0, text);
        }
    }
    lines.join("\n").trim().to_string()
}

/// How many characters the cursor is away from a cell of the line being typed, which is tagged
/// `tag`. Negative is back. None if there is nothing typed on that row.
///
/// Counted from the cursor, not from the start of the line: after a resize zsh draws the prompt
/// again under the same tag. Too many is fine, the shell stops at either end of what is typed.
pub fn typed_distance<T>(term: &Term<T>, tag: (u64, u32), mut to: Point) -> Option<i32> {
    let columns = term.columns();
    let tagged = |line: i32, c: usize| cell_part(&term.grid()[Line(line)][Column(c)]) == Some(tag);
    // The columns a row's text is in, up to the first gap: a right-hand prompt comes after one.
    let text = |line: i32| {
        let start = (0..columns).find(|c| tagged(line, *c))?;
        Some(start..(start..columns).find(|c| !tagged(line, *c)).unwrap_or(columns))
    };
    text(to.line.0)?;
    if term.grid()[to].flags.contains(Flags::WIDE_CHAR_SPACER) {
        to.column.0 = to.column.0.saturating_sub(1);
    }
    let from = term.grid().cursor.point;
    let (first, last) = (from.min(to), from.max(to));
    let mut count = 0;
    for line in first.line.0..=last.line.0 {
        let row = &term.grid()[Line(line)];
        let mut cells = text(line).unwrap_or(0..0);
        // A row that is not full ends in a line feed. Spaces before it are what zsh left when
        // something was deleted.
        let broken = line < last.line.0 && cells.end < columns;
        if broken {
            while !cells.is_empty() && row[Column(cells.end - 1)].c == ' ' {
                cells.end -= 1;
            }
        }
        if line == first.line.0 {
            cells.start = cells.start.max(first.column.0);
        }
        if line == last.line.0 {
            cells.end = cells.end.min(last.column.0);
        }
        count += broken as i32;
        for cell in cells.map(|c| &row[Column(c)]) {
            if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                count += 1 + cell.zerowidth().map_or(0, |marks| marks.len() as i32);
            }
        }
    }
    Some(if to < from { -count } else { count })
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

/// A block's command and output, for the clipboard. The command is kept exactly as it was.
pub fn copy_text<T>(term: &Term<T>, block: &Block) -> Option<String> {
    let parts = [block.command.clone(), output_text(term, block.id).map(|text| without_icons(&text))];
    let parts: Vec<String> = parts.into_iter().flatten().filter(|text| !text.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// One of the private characters that Nerd Fonts keep their icons in.
fn is_icon(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}')
}

/// What to draw for a character of the line numbers that `cat` gets in `shell/kubbur.zsh`. They are
/// private characters no font uses, so that they are told apart from the text and count as icons here.
pub fn line_number(c: char) -> Option<char> {
    matches!(c, '\u{100020}' | '\u{100030}'..='\u{100039}').then(|| (c as u32 as u8) as char)
}

/// Text off the screen without the icons `eza` and prompts print, nor the space after each. They are
/// private characters of Nerd Fonts, and mean nothing or show as boxes where they are pasted.
/// Line numbers go the same way.
pub fn without_icons(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if is_icon(c) {
            chars.next_if_eq(&' ');
        } else {
            out.push(c);
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_local_prompt_ends_a_command_that_never_reported() {
        let mut blocks = Blocks::default();
        let id = blocks.begin(Source::Local);
        blocks.start_command("exec zsh".into());
        assert!(blocks.get(id).unwrap().is_running());
        blocks.begin(Source::Local);
        let block = blocks.get(id).unwrap();
        assert!(!block.is_running() && block.exit.is_none() && block.duration.is_some());
    }

    #[test]
    fn icons_are_not_copied() {
        assert_eq!(without_icons("\u{e5fb} .git   \u{f08de} src\n\u{f02a2} .gitignore"), ".git   src\n.gitignore");
        assert_eq!(without_icons("\u{e0a0}main  þú 日本 🎉 ─ é"), "main  þú 日本 🎉 ─ é");
    }

    #[test]
    fn line_numbers_are_drawn_as_digits_and_not_copied() {
        let text = "\u{100020}\u{100031}\u{100039}   indented\n\u{100020}\u{100032}\u{100030} \n";
        assert_eq!(text.chars().map(|c| line_number(c).unwrap_or(c)).collect::<String>(), " 19   indented\n 20 \n");
        assert_eq!(without_icons(text), "  indented\n\n");
        assert!(['1', ' ', '\u{e5ff}', '\u{10002f}', '\u{10003a}'].into_iter().all(|c| line_number(c).is_none()));
    }
}
