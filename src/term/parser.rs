//! Tells text from escape sequences, and has the terminal do what they say.
//!
//! The states are those of https://vt100.net/emu/dec_ansi_parser, for UTF-8 and without the
//! 8-bit controls. What the sequences mean follows `vte`, which this replaced.

use std::time::{Duration, Instant};

use super::{CursorShape, CursorStyle, Erase, Event, Term, TermMode};
use super::grid::{BACKGROUND, CURSOR, Color, FOREGROUND, Flags};
use crate::config::Rgb;

/// A program that says it is drawing a frame has this long to finish it.
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// Nor may the frame be longer than this.
const MAX_SYNC: usize = 2 * 1024 * 1024;
const SYNC_BEGIN: &[u8; 8] = b"\x1b[?2026h";
const SYNC_END: &[u8; 8] = b"\x1b[?2026l";

/// Of a sequence with more of them nothing is done.
const MAX_PARAMS: usize = 32;
/// A title, link or clipboard text longer than this is ignored, as is one that never ends.
const MAX_OSC: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Default)]
enum State {
    #[default]
    Ground,
    Escape,
    /// After `ESC [`, up to the first parameter.
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    Osc,
    /// Strings nothing is done with, up to the next escape.
    Ignored,
}

#[derive(Default)]
pub struct Processor {
    state: State,
    /// The first bytes of a character whose others have not come yet.
    held: Vec<u8>,
    intermediates: Vec<u8>,
    params: Params,
    osc: Vec<u8>,
    /// For the sequence that repeats it.
    last_printed: Option<char>,
    /// When a synchronized update is cut off, while there is one.
    sync: Option<Instant>,
    /// What has come of it.
    synced: Vec<u8>,
}

/// Numbers separated by semicolons, each of which can have more behind colons.
#[derive(Default)]
struct Params {
    numbers: Vec<u16>,
    /// Where each group begins.
    groups: Vec<usize>,
    /// The last number is still being read, and whether it goes with the ones before it.
    current: u16,
    joined: bool,
    too_many: bool,
}

impl Params {
    fn clear(&mut self) {
        self.numbers.clear();
        self.groups.clear();
        (self.current, self.joined, self.too_many) = (0, false, false);
    }

    fn digit(&mut self, digit: u8) {
        self.current = self.current.saturating_mul(10).saturating_add(digit as u16);
    }

    /// The number is complete; `joined` says how the next one belongs to it.
    fn push(&mut self, joined: bool) {
        if self.numbers.len() == MAX_PARAMS {
            self.too_many = true;
            return;
        }
        if !self.joined {
            self.groups.push(self.numbers.len());
        }
        self.numbers.push(self.current);
        (self.current, self.joined) = (0, joined);
    }

    fn iter(&self) -> impl Iterator<Item = &[u16]> {
        let ends = self.groups.iter().skip(1).copied().chain([self.numbers.len()]);
        self.groups.iter().zip(ends).map(|(from, to)| &self.numbers[*from..to])
    }
}

/// Where the first byte is that `wanted` holds for. Looks at a block at a time, which the compiler
/// makes faster than one by one.
pub fn find(bytes: &[u8], wanted: impl Fn(u8) -> bool) -> Option<usize> {
    let (blocks, _) = bytes.as_chunks::<32>();
    let skipped = blocks.iter().take_while(|block| !block.iter().fold(false, |any, b| any | wanted(*b))).count() * 32;
    bytes[skipped..].iter().position(|b| wanted(*b)).map(|at| skipped + at)
}

impl Processor {
    pub fn new() -> Self {
        Self::default()
    }

    /// When what a synchronized update holds back has to be shown, with `stop_sync`.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.sync
    }

    pub fn advance(&mut self, term: &mut Term, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            let used = match self.sync {
                Some(_) => self.hold_back(term, rest),
                None => self.parse(term, rest, true),
            };
            rest = &rest[used..];
        }
    }

    /// Ends a synchronized update.
    pub fn stop_sync(&mut self, term: &mut Term) {
        let synced = std::mem::take(&mut self.synced);
        self.parse(term, &synced, false);
        self.sync = None;
    }

    fn hold_back(&mut self, term: &mut Term, bytes: &[u8]) -> usize {
        if self.synced.len() + bytes.len() >= MAX_SYNC {
            self.stop_sync(term);
            return self.parse(term, bytes, true);
        }
        // The end, or the start of another, can have been cut in two.
        let from = self.synced.len().saturating_sub(SYNC_END.len() - 1);
        self.synced.extend_from_slice(bytes);
        let last = |what: &[u8]| self.synced[from..].windows(what.len()).rposition(|at| at == what).map(|at| from + at);
        let (begin, end) = (last(SYNC_BEGIN), last(SYNC_END));
        if begin.is_some() {
            self.sync = Some(Instant::now() + SYNC_TIMEOUT);
        }
        match (begin, end) {
            // The next frame has begun already.
            (Some(begin), Some(end)) if begin > end => {
                let synced = std::mem::take(&mut self.synced);
                let deadline = self.sync;
                self.parse(term, &synced[..begin], false);
                self.sync = deadline;
                self.synced = synced[begin..].to_vec();
            },
            (_, Some(_)) => self.stop_sync(term),
            _ => {},
        }
        bytes.len()
    }

    /// Returns how many bytes were used: fewer than there are only if `may_sync` and a
    /// synchronized update begins.
    fn parse(&mut self, term: &mut Term, bytes: &[u8], may_sync: bool) -> usize {
        let mut at = 0;
        while at < bytes.len() {
            if self.state == State::Ground {
                at += self.text(term, &bytes[at..]);
            } else {
                let was = self.sync;
                self.step(term, bytes[at]);
                at += 1;
                if may_sync && was.is_none() && self.sync.is_some() {
                    return at;
                }
            }
        }
        at
    }

    fn escape(&mut self) {
        self.state = State::Escape;
        self.intermediates.clear();
        self.params.clear();
    }

    /// Text and control characters, up to and including the next escape.
    fn text(&mut self, term: &mut Term, bytes: &[u8]) -> usize {
        let mut at = 0;
        while at < bytes.len() {
            let rest = &bytes[at..];
            if !self.held.is_empty() {
                at += self.complete(term, rest);
                continue;
            }
            match rest[0] {
                b' '..=b'~' => {
                    let length = find(rest, |b| !matches!(b, b' '..=b'~')).unwrap_or(rest.len());
                    term.print_ascii(&rest[..length]);
                    self.last_printed = Some(rest[length - 1] as char);
                    at += length;
                },
                0x1b => {
                    self.escape();
                    return at + 1;
                },
                0x7f => at += 1,
                byte @ 0..0x20 => {
                    control(term, byte);
                    at += 1;
                },
                _ => at += self.complete(term, rest),
            }
        }
        at
    }

    /// One character of several bytes, some of which may be held. Returns how many were used.
    fn complete(&mut self, term: &mut Term, bytes: &[u8]) -> usize {
        let held = self.held.len();
        let mut buf = [0; 4];
        let length = bytes.len().min(4 - held);
        buf[..held].copy_from_slice(&self.held);
        buf[held..held + length].copy_from_slice(&bytes[..length]);
        let all = &buf[..held + length];
        let valid = match std::str::from_utf8(all) {
            Ok(text) => text,
            Err(e) if e.valid_up_to() > 0 => std::str::from_utf8(&all[..e.valid_up_to()]).unwrap_or_default(),
            Err(e) => {
                let Some(wrong) = e.error_len() else {
                    self.held.extend_from_slice(&bytes[..length]);
                    return length;
                };
                self.held.clear();
                // A lone byte from 0x80 to 0x9f is an 8-bit control, which nothing uses.
                if held > 0 || wrong > 1 || bytes[0] > 0x9f {
                    self.print(term, '\u{fffd}');
                }
                return wrong - held;
            },
        };
        self.held.clear();
        let c = valid.chars().next().unwrap_or('\u{fffd}');
        if !c.is_control() {
            self.print(term, c);
        }
        c.len_utf8() - held
    }

    fn print(&mut self, term: &mut Term, c: char) {
        term.input(c);
        self.last_printed = Some(c);
    }

    fn step(&mut self, term: &mut Term, byte: u8) {
        match (self.state, byte) {
            (State::Osc, 0x07 | 0x18 | 0x1a | 0x1b) => {
                let osc = std::mem::take(&mut self.osc);
                if osc.len() < MAX_OSC {
                    command(term, &osc, if byte == 0x07 { "\x07" } else { "\x1b\\" });
                }
                match byte {
                    0x1b => self.escape(),
                    _ => self.state = State::Ground,
                }
            },
            (State::Osc, 0..0x20) => {},
            (State::Osc, _) => {
                if self.osc.len() < MAX_OSC {
                    self.osc.push(byte);
                }
            },
            (_, 0x18 | 0x1a) => self.state = State::Ground,
            (_, 0x1b) => self.escape(),
            (State::Ignored, _) => {},
            (_, 0..0x20) => control(term, byte),
            (_, 0x7f..) => {},

            (State::Escape, 0x20..0x30) => self.intermediates.push(byte),
            (State::Escape, b'[') if self.intermediates.is_empty() => self.state = State::CsiEntry,
            (State::Escape, b']') if self.intermediates.is_empty() => {
                self.osc.clear();
                self.state = State::Osc;
            },
            (State::Escape, b'P' | b'X' | b'^' | b'_') if self.intermediates.is_empty() => self.state = State::Ignored,
            (State::Escape, _) => {
                self.state = State::Ground;
                escape(term, &self.intermediates, byte);
            },

            (State::CsiIgnore, 0x40..) => self.state = State::Ground,
            (State::CsiIgnore, _) => {},
            (_, 0x40..) => {
                self.state = State::Ground;
                self.params.push(false);
                self.sequence(term, byte);
            },
            (_, 0x20..0x30) => {
                self.intermediates.push(byte);
                self.state = State::CsiIntermediate;
            },
            (State::CsiIntermediate, _) => self.state = State::CsiIgnore,
            (State::CsiEntry, b'<'..=b'?') => {
                self.intermediates.push(byte);
                self.state = State::CsiParam;
            },
            (_, b'<'..=b'?') => self.state = State::CsiIgnore,
            _ => {
                self.state = State::CsiParam;
                match byte {
                    b':' | b';' => self.params.push(byte == b':'),
                    _ => self.params.digit(byte - b'0'),
                }
            },
        }
        // Nothing has this many, and there may be no end to them.
        self.intermediates.truncate(3);
    }

    /// `ESC [ ... byte`
    fn sequence(&mut self, term: &mut Term, byte: u8) {
        if self.params.too_many {
            return;
        }
        let mut params = self.params.iter();
        // 0 is the same as nothing.
        let mut next = |default: u16| params.next().map(|group| group[0]).filter(|n| *n != 0).unwrap_or(default);
        match (byte, &self.intermediates[..]) {
            (b'@', []) => term.insert_blank(next(1).into()),
            (b'A', []) => term.move_lines(-i32::from(next(1))),
            (b'B' | b'e', []) => term.move_lines(next(1).into()),
            (b'b', []) => {
                if let Some(c) = self.last_printed {
                    (0..next(1)).for_each(|_| term.input(c));
                }
            },
            (b'C' | b'a', []) => term.move_forward(next(1).into()),
            (b'D', []) => term.move_backward(next(1).into()),
            (b'E', []) => {
                term.move_lines(next(1).into());
                term.carriage_return();
            },
            (b'F', []) => {
                term.move_lines(-i32::from(next(1)));
                term.carriage_return();
            },
            (b'G' | b'`', []) => term.goto_col(next(1) as usize - 1),
            (b'H' | b'f', []) => {
                let line = next(1) as i32 - 1;
                term.goto(line, next(1) as usize - 1);
            },
            (b'd', []) => term.goto(next(1) as i32 - 1, term.grid().cursor.point.column.0),
            (b'I', []) => term.move_tabs(next(1), true),
            (b'Z', []) => term.move_tabs(next(1), false),
            (b'J', []) => match next(0) {
                0 => term.clear_screen(Erase::After),
                1 => term.clear_screen(Erase::Before),
                2 => term.clear_screen(Erase::All),
                3 => term.clear_history(),
                _ => {},
            },
            (b'K', []) => match next(0) {
                0 => term.clear_line(Erase::After),
                1 => term.clear_line(Erase::Before),
                2 => term.clear_line(Erase::All),
                _ => {},
            },
            (b'L', []) => term.insert_lines(next(1).into()),
            (b'M', []) => term.delete_lines(next(1).into()),
            (b'P', []) => term.delete_chars(next(1).into()),
            (b'S', []) => term.scroll_up(next(1).into()),
            (b'T', []) => term.scroll_down(next(1).into()),
            (b'X', []) => term.erase_chars(next(1).into()),
            (b'W', [b'?']) if next(0) == 5 => term.reset_tabs(),
            (b'g', []) => match next(0) {
                0 => term.set_tab(false),
                3 => term.clear_tabs(),
                _ => {},
            },
            (b'c', []) if next(0) == 0 => term.reply("\x1b[?6c".into()),
            // Of alacritty 0.26, which some programs know.
            (b'c', [b'>']) if next(0) == 0 => term.reply("\x1b[>0;2600;1c".into()),
            (b'n', []) => match next(0) {
                5 => term.reply("\x1b[0n".into()),
                6 => {
                    let at = term.grid().cursor.point;
                    term.reply(format!("\x1b[{};{}R", at.line.0 + 1, at.column.0 + 1));
                },
                _ => {},
            },
            (b'h' | b'l', []) => {
                for group in params {
                    if group[0] == 4 {
                        term.set_mode(TermMode::INSERT, byte == b'h');
                    }
                }
            },
            (b'h' | b'l', [b'?']) => {
                for group in params {
                    if group[0] == 2026 && byte == b'h' {
                        self.sync = Some(Instant::now() + SYNC_TIMEOUT);
                    }
                    term.set_private_mode(group[0], byte == b'h');
                }
            },
            (b'p', [b'$']) => {
                let mode = next(0);
                let state = if mode == 4 { 2 - term.mode().contains(TermMode::INSERT) as u8 } else { 0 };
                term.reply(format!("\x1b[{mode};{state}$y"));
            },
            (b'p', [b'?', b'$']) => {
                let mode = next(0);
                term.reply(format!("\x1b[?{mode};{}$y", term.private_mode_state(mode)));
            },
            (b'm', []) => attributes(term, params),
            (b'q', [b' ']) => {
                let style = next(0);
                let shape = match style {
                    0 => None,
                    1 | 2 => Some(CursorShape::Block),
                    3 | 4 => Some(CursorShape::Underline),
                    5 | 6 => Some(CursorShape::Beam),
                    _ => return,
                };
                term.cursor_style = shape.map(|shape| CursorStyle { shape, blinking: style % 2 == 1 });
            },
            (b'r', []) => {
                let top = next(1) as usize;
                term.set_scroll_region(top, match next(0) {
                    0 => usize::MAX,
                    bottom => bottom.into(),
                });
            },
            (b's', []) => term.save_cursor(),
            (b'u', []) => term.restore_cursor(),
            (b't', []) => match next(1) {
                14 => term.send(Event::PixelSize),
                18 => term.reply(format!("\x1b[8;{};{}t", term.screen_lines(), term.columns())),
                22 => term.push_title(),
                23 => term.pop_title(),
                _ => {},
            },
            _ => {},
        }
    }
}

fn control(term: &mut Term, byte: u8) {
    match byte {
        0x07 => term.send(Event::Bell),
        0x08 => term.backspace(),
        b'\t' => term.put_tab(),
        b'\n' | 0x0b | 0x0c => term.linefeed(),
        b'\r' => term.carriage_return(),
        0x0e => term.use_charset(1),
        0x0f => term.use_charset(0),
        _ => {},
    }
}

/// `ESC ... byte`
fn escape(term: &mut Term, intermediates: &[u8], byte: u8) {
    match (byte, intermediates) {
        (b'B' | b'0', [set @ b'('..=b'+']) => term.set_charset((set - b'(').into(), byte == b'0'),
        (b'D', []) => term.linefeed(),
        (b'E', []) => {
            term.linefeed();
            term.carriage_return();
        },
        (b'H', []) => term.set_tab(true),
        (b'M', []) => term.reverse_index(),
        (b'Z', []) => term.reply("\x1b[?6c".into()),
        (b'c', []) => term.reset(),
        (b'7', []) => term.save_cursor(),
        (b'8', []) => term.restore_cursor(),
        (b'8', [b'#']) => term.fill_with_e(),
        _ => {},
    }
}

/// `ESC ] ...`, which are answered with the same `end` as they had.
fn command(term: &mut Term, osc: &[u8], end: &'static str) {
    let mut parts = osc.split(|b| *b == b';');
    let code = parts.next().unwrap_or_default();
    let args: Vec<&[u8]> = parts.collect();
    let text = |part: &[u8]| std::str::from_utf8(part).unwrap_or_default().to_string();
    match (code, &args[..]) {
        (b"0" | b"2", [_, ..]) => {
            let title: Vec<&str> = args.iter().filter_map(|part| std::str::from_utf8(part).ok()).collect();
            term.title = Some(title.join(";").trim().to_string());
        },
        (b"4", _) if args.len().is_multiple_of(2) => {
            for pair in args.as_chunks::<2>().0 {
                let Some(index) = number(pair[0]) else { continue };
                color(term, index.into(), pair[1], || format!("4;{index}"), end);
            }
        },
        // The address may have semicolons of its own.
        (b"8", [params, address, more @ ..]) => {
            let address = more.iter().fold(text(address), |address, part| address + ";" + &text(part));
            // Two of the same address and id are one link. Kubbur only looks at one cell at a time.
            _ = params;
            term.set_link((!address.is_empty()).then(|| address.into()));
        },
        (b"10" | b"11" | b"12", [_, ..]) => {
            let first = (code[1] - b'0') as usize;
            for (n, arg) in args.iter().enumerate().take(CURSOR - FOREGROUND + 1 - first) {
                color(term, FOREGROUND + first + n, arg, || (10 + first + n).to_string(), end);
            }
        },
        (b"50", [shape, ..]) => {
            let shape = match shape.strip_prefix(b"CursorShape=").and_then(<[u8]>::first) {
                Some(b'0') => CursorShape::Block,
                Some(b'1') => CursorShape::Beam,
                Some(b'2') => CursorShape::Underline,
                _ => return,
            };
            term.cursor_style.get_or_insert_default().shape = shape;
        },
        // Programs may put text on the clipboard, but not see what is there.
        (b"52", [target, data, ..]) if matches!(target.first(), None | Some(b'c' | b'p' | b's')) && *data != b"?" => {
            if let Some(text) = crate::base64::decode(data).and_then(|bytes| String::from_utf8(bytes).ok()) {
                term.send(Event::Copy(text));
            }
        },
        (b"104", [] | [b"", ..]) => term.colors[..256].fill(None),
        (b"104", _) => args.iter().filter_map(|arg| number(arg)).for_each(|index| term.colors[index as usize] = None),
        (b"110", _) => term.colors[FOREGROUND] = None,
        (b"111", _) => term.colors[BACKGROUND] = None,
        (b"112", _) => term.colors[CURSOR] = None,
        _ => {},
    }
}

/// Sets a colour, or answers what it is.
fn color(term: &mut Term, index: usize, value: &[u8], name: impl Fn() -> String, end: &'static str) {
    if value == b"?" {
        term.send(Event::Color { index, name: name(), end });
    } else if let Some(color) = parse_color(value) {
        term.colors[index] = Some(color);
    }
}

/// 0 to 255.
fn number(text: &[u8]) -> Option<u8> {
    std::str::from_utf8(text).ok().filter(|text| text.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// As X11 has them: `#rgb` with one to four digits each, or `rgb:r/g/b`.
fn parse_color(text: &[u8]) -> Option<Rgb> {
    let text = std::str::from_utf8(text).ok()?;
    let digits = |part: &str| {
        let fine = (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit());
        u32::from_str_radix(part, 16).ok().filter(|_| fine)
    };
    if let Some(parts) = text.strip_prefix("rgb:") {
        let mut parts = parts.split('/').map(|part| Some((255 * digits(part)? / (16u32.pow(part.len() as u32) - 1)) as u8));
        let color = [parts.next()??, parts.next()??, parts.next()??];
        return parts.next().is_none().then_some(color);
    }
    let text = text.strip_prefix('#').filter(|text| text.is_ascii() && text.len() % 3 == 0)?;
    let length = text.len() / 3;
    let part = |n: usize| Some(((digits(&text[n * length..(n + 1) * length])? << 4) >> (4 * (length - 1))) as u8);
    Some([part(0)?, part(1)?, part(2)?])
}

/// Colours and styles.
fn attributes<'a>(term: &mut Term, mut params: impl Iterator<Item = &'a [u16]>) {
    while let Some(group) = params.next() {
        let cell = &mut term.grid_mut().cursor.template;
        match *group {
            [0] => {
                (cell.fg, cell.bg, cell.flags) = (Color::TEXT, Color::GROUND, Flags::empty());
                cell.edit_extra(|extra| extra.underline = None);
            },
            [1] => cell.flags.insert(Flags::BOLD),
            [2] => cell.flags.insert(Flags::DIM),
            [3] => cell.flags.insert(Flags::ITALIC),
            [4, 0] | [24] => cell.flags.remove(Flags::UNDERLINE),
            // Double, curly, dotted and dashed ones are all drawn the same.
            [4, ..] => cell.flags.insert(Flags::UNDERLINE),
            [7] => cell.flags.insert(Flags::INVERSE),
            [8] => cell.flags.insert(Flags::HIDDEN),
            [9] => cell.flags.insert(Flags::STRIKEOUT),
            [21] => cell.flags.remove(Flags::BOLD),
            [22] => cell.flags.remove(Flags::BOLD | Flags::DIM),
            [23] => cell.flags.remove(Flags::ITALIC),
            [27] => cell.flags.remove(Flags::INVERSE),
            [28] => cell.flags.remove(Flags::HIDDEN),
            [29] => cell.flags.remove(Flags::STRIKEOUT),
            [n @ 30..=37] => cell.fg = Color::Index(n - 30),
            [n @ 90..=97] => cell.fg = Color::Index(n - 90 + 8),
            [39] => cell.fg = Color::TEXT,
            [n @ 40..=47] => cell.bg = Color::Index(n - 40),
            [n @ 100..=107] => cell.bg = Color::Index(n - 100 + 8),
            [49] => cell.bg = Color::GROUND,
            [59] => cell.edit_extra(|extra| extra.underline = None),
            [what @ (38 | 48 | 58), ref more @ ..] => {
                // `38;2;r;g;b`, `38:2:r:g:b`, or as the standard has it with a colour space after the 2.
                let color = match more {
                    [] => extended(&mut params.by_ref().map(|group| group[0])),
                    [2, _, r, g, b, ..] => extended(&mut [2, *r, *g, *b].into_iter()),
                    _ => extended(&mut more.iter().copied()),
                };
                match (color, what) {
                    (None, _) => {},
                    (Some(color), 38) => cell.fg = color,
                    (Some(color), 48) => cell.bg = color,
                    (color, _) => cell.edit_extra(|extra| extra.underline = color),
                }
            },
            _ => {},
        }
    }
}

fn extended(params: &mut dyn Iterator<Item = u16>) -> Option<Color> {
    let kind = params.next()?;
    let mut byte = || u8::try_from(params.next()?).ok();
    match kind {
        2 => Some(Color::Rgb([byte()?, byte()?, byte()?])),
        5 => Some(Color::Index(byte()?.into())),
        _ => None,
    }
}
