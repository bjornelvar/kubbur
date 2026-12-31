//! Random input into the emulator and everything that reads it. A panic here would close
//! every tab (release builds abort), and a loop would freeze one.
//!
//! Short and fixed by default. For a long run:
//!   KUBBUR_FUZZ_FROM=0 KUBBUR_FUZZ_SEEDS=100000 cargo test random_input -- --nocapture
//! A failure names its seed; KUBBUR_FUZZ_FROM=<seed> KUBBUR_FUZZ_SEEDS=1 runs just that one.

use super::*;
use crate::osc::{Scanner, Segment};
use crate::search::Search;
use crate::term::grid::{Flags, Scroll};
use crate::term::select::{Selection, SelectionType, Side};

pub(crate) struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n.max(1)
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn number(&mut self) -> String {
        match self.below(6) {
            0 => String::new(),
            1 => "0".into(),
            2 => "99999999999".into(),
            3 => "-1".into(),
            4 => self.below(5).to_string(),
            _ => self.below(80).to_string(),
        }
    }
}

const MARKS: &[&str] = &[
    "133;A", "133;A;kubbur=local", "133;A;kubbur=Linux/bash", "133;A;kubbur=a b;kubbur=local", "133;B",
    "133;C", "133;C;cmdline_url=ls%20-l", "133;C;cmdline_url=%", "133;C;cmdline_url=%zz%0a%1b%e6%97",
    "133;D", "133;D;0", "133;D;1;kubbur=local", "133;D;-5", "133;D;99999999999", "133;D;x;kubbur=Linux/zsh",
    "133;", "133", "133;Z", "133;N;7", "133;N;120", "133;N;99999999999", "133;N", "7;file:///tmp", "7;file:///a%20b/%ff", "7;file://host/x", "7;file://localhost/x",
    "7;", "7;file://", "7;file:///", "8;;http://a.b", "8;id=1;http://a.b/%", "8;;", "0;title", "52;c;aGk=",
    "52;c;?", "4;1;?", "10;?", "11;rgb:1/2/3", "104", "112", "1337;x", "9;4;1;50", "777;notify;a;b",
];

const TEXT: &[&str] = &[
    "hello", " ", "\r\n", "\n", "\r", "\t", "\u{8}", "漢字", "e\u{301}\u{301}\u{301}", "\u{301}", "👨\u{200d}👩\u{200d}👧",
    "\u{fe0f}", "\u{1f1ee}\u{1f1f8}", "þetta", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", "\u{0}", "\u{7f}", "\u{9b}31m", "\u{9d}0;t\u{9c}",
];

const CSI: &[&str] = &[
    "m", "H", "r", "S", "T", "L", "M", "@", "P", "X", "A", "B", "C", "D", "E", "F", "G", "d", "J", "K", "b", "g", "I",
    "Z", "n", "c", "t", "s", "u", "q", "h", "l", "p", "~", "f", "e", "`", "a", "i", "x", "y",
];

const MODES: &[&str] = &[
    "?1049", "?47", "?1047", "?1048", "?2026", "?3", "?6", "?7", "?25", "?1000", "?1006", "?2004", "?1", "?12", "?69",
    "4", "20", "?9", "?1004", "?2",
];

const ESC: &[&str] = &["c", "M", "D", "E", "7", "8", "H", "=", ">", "#8", "(0", "(B", "\\", "N", "O", "[", "]", "P", "^", "_", "X"];

const UTF8_CUT: &[&[u8]] = &[&[0xe6, 0x97], &[0xf0, 0x9f], &[0xf0, 0x9f, 0x91], &[0xc3], &[0xff], &[0x80], &[0xed, 0xa0, 0x80], &[0xc0, 0xaf]];

fn piece(rng: &mut Rng, out: &mut Vec<u8>, longest: usize) {
    match rng.below(14) {
        0 => {
            for _ in 0..rng.below(40) {
                out.push(rng.next() as u8);
            }
        },
        1..=3 => {
            out.extend_from_slice(b"\x1b]");
            out.extend_from_slice(rng.pick(MARKS).as_bytes());
            match rng.below(5) {
                0 => out.extend_from_slice(b"\x1b\\"),
                1 => {},
                2 => out.push(0x1b),
                _ => out.push(7),
            }
        },
        4 | 5 => {
            let params: Vec<String> = (0..rng.below(5)).map(|_| rng.number()).collect();
            out.extend_from_slice(format!("\x1b[{}{}", params.join(";"), rng.pick(CSI)).as_bytes());
        },
        6 => {
            let on = if rng.below(2) == 0 { 'h' } else { 'l' };
            out.extend_from_slice(format!("\x1b[{}{on}", rng.pick(MODES)).as_bytes());
        },
        7 => out.extend_from_slice(format!("\x1b{}", rng.pick(ESC)).as_bytes()),
        8 => out.extend_from_slice(rng.pick(UTF8_CUT)),
        9 => {
            // A very long string, sometimes never ended.
            out.extend_from_slice(rng.pick(&["\x1b]133;C;cmdline_url=", "\x1b]0;", "\x1b]7;file://", "\x1bP", "\x1b]8;;", "\x1b_"]).as_bytes());
            let n = [10, 5_000, 70_000, 300_000][rng.below(4)].min(longest);
            out.resize(out.len() + n, b'a' + rng.below(26) as u8);
            if rng.below(2) == 0 {
                out.push(7);
            }
        },
        10 => {
            for _ in 0..rng.below(30) {
                out.extend_from_slice(b"line of output\r\n");
            }
        },
        _ => out.extend_from_slice(rng.pick(TEXT).as_bytes()),
    }
}

/// What drawing and the user do with the terminal between chunks.
fn poke(rng: &mut Rng, state: &mut State, search: &mut Search) {
    let op = rng.below(14);
    poke_op(op, rng, state, search);
    let g = state.term.grid();
    assert!(g.display_offset() <= g.history_size(), "after op {op}");
}

fn poke_op(op: usize, rng: &mut Rng, state: &mut State, search: &mut Search) {
    let (columns, rows) = (state.term.columns(), state.term.screen_lines());
    let (top, bottom) = (state.term.topmost_line().0, state.term.bottommost_line().0);
    let line = |rng: &mut Rng| Line(top + rng.below((bottom - top + 1) as usize) as i32);
    match op {
        0 => {
            let size = Size { columns: [2, 2, 3, 5, 20, 60, 200][rng.below(7)], rows: [2, 2, 3, 4, 12, 50][rng.below(6)] };
            state.resize(size);
        },
        1 => {
            let id = state.blocks.last().map_or(0, |b| b.id).saturating_sub(rng.below(4) as u64);
            let id = if rng.below(8) == 0 { u64::MAX } else { id };
            if let Some(r) = blocks::range(&state.term, id) {
                assert!(r.start <= r.end || r.output > r.end, "{r:?}");
            }
            let _ = blocks::output_text(&state.term, id);
            let _ = state.blocks.get(id).and_then(|block| blocks::copy_text(&state.term, block));
        },
        2 => {
            let l = line(rng);
            let _ = blocks::block_at(&state.term, l);
            let _ = blocks::row_tag(&state.term, l);
        },
        3 => {
            let from = state.blocks.last().map(|b| b.id).filter(|_| rng.below(3) > 0);
            let _ = blocks::neighbour(&state.term, &state.blocks, from, rng.below(2) == 0);
        },
        4 => {
            let kind = [SelectionType::Simple, SelectionType::Semantic, SelectionType::Lines][rng.below(3)];
            let point = |rng: &mut Rng| Point::new(line(rng), Column(rng.below(columns)));
            let side = |rng: &mut Rng| if rng.below(2) == 0 { Side::Left } else { Side::Right };
            let mut selection = Selection::new(kind, point(rng), side(rng));
            selection.update(point(rng), side(rng));
            state.term.selection = Some(selection);
        },
        5 => {
            let _ = state.term.selected_text();
            if rng.below(3) == 0 {
                state.term.selection = None;
            }
        },
        6 => {
            let scroll = [Scroll::Top, Scroll::Bottom, Scroll::PageUp, Scroll::PageDown, Scroll::Delta(rng.below(40) as i32 - 20)];
            state.term.scroll_display(*rng.pick(&scroll));
        },
        7 => {
            // Cmd+K
            state.term.clear_history();
            state.changes += 1;
            if rng.below(2) == 0 {
                state.drop_history_on_clear();
            }
        },
        8 => {
            search.query = ["a", "e", "line", "漢", "e\u{301}", "L", "x", "ab", " ", "é"][rng.below(10)].into();
            search.block = state.blocks.last().map(|b| b.id).filter(|_| rng.below(3) == 0);
            search.scan(&state.term, state.changes, rng.below(2) == 0);
        },
        9 => search.step(&state.term, state.changes, rng.below(2) == 0),
        10 => {
            let history = state.term.grid().history_size();
            let _ = (search.label(), search.is_empty(), search.current(history));
            let offset = state.term.grid().display_offset() as i32;
            let (first, last) = (Line(-offset), Line(rows as i32 - 1 - offset));
            for (hit, _) in search.visible(history, first, last) {
                assert!(hit.start <= hit.end || hit.start.line == hit.end.line, "{hit:?}");
            }
        },
        11 => {
            let query = state.term.selection.as_ref().map_or("", |_| "a").to_string();
            let _ = crate::search::find(&state.term, &query, state.term.topmost_line()..=state.term.bottommost_line());
        },
        _ => draw(state),
    }
}

/// The reading the renderer does each frame.
fn draw(state: &State) {
    let term = &state.term;
    let offset = term.grid().display_offset() as i32;
    let selection = term.selection.as_ref().and_then(|s| s.range(term));
    let _ = term.cursor();
    for row in 0..term.screen_lines() {
        let line = Line(row as i32 - offset);
        let _ = blocks::row_tag(term, line);
        for column in 0..term.columns() {
            let cell = &term.grid()[line][Column(column)];
            let _ = (cell.marks().len(), cell.link().map(str::len));
            let _ = selection.is_some_and(|s| s.contains(Point::new(line, Column(column))));
        }
    }
    let _ = blocks::typed_text(term, state.input.0, state.input.1);
}

/// Both halves of a wide character, or neither.
fn check_wide(state: &State) {
    let grid = state.term.grid();
    for line in grid.topmost_line().0..=grid.bottommost_line().0 {
        let cells = grid[Line(line)].cells();
        for (column, cell) in cells.iter().enumerate() {
            let next = cells.get(column + 1).is_some_and(|next| next.flags.contains(Flags::WIDE_CHAR_SPACER));
            assert_eq!(cell.flags.contains(Flags::WIDE_CHAR), next, "line {line}, column {column}");
        }
        assert!(!cells[0].flags.contains(Flags::WIDE_CHAR_SPACER), "line {line}");
    }
}

/// What panicked, if anything: a seed to rerun.
struct Seed(u64);

impl Drop for Seed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("fuzz failure: seed {}", self.0);
        }
    }
}

fn run(seed: u64) {
    let _seed = Seed(seed);
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    for _ in 0..4 {
        rng.next();
    }
    let (writer, sent) = std::sync::mpsc::channel();
    let listener = Listener::new(writer, Arc::new(|_| {}));
    let size = Size { columns: [2, 3, 10, 40, 80][rng.below(5)], rows: [2, 3, 6, 24][rng.below(4)] };
    let queued = if rng.below(2) == 0 { vec!["ls".into(), "pwd".into()] } else { Vec::new() };
    let mut state = State::new(size, [0, 1, 20, 200][rng.below(4)], listener, queued);
    let mut search = Search::new(None);
    for _ in 0..30 + rng.below(40) {
        let mut chunk = Vec::new();
        for _ in 0..1 + rng.below(12) {
            piece(&mut rng, &mut chunk, usize::MAX);
        }
        // Cut at random points, as the PTY does.
        let mut rest = &chunk[..];
        while !rest.is_empty() {
            let n = if rng.below(3) == 0 { rng.below(rest.len() + 1) } else { rest.len() };
            let (now, later) = rest.split_at(n.max(1).min(rest.len()));
            state.advance(now);
            let g = state.term.grid();
            assert!(g.display_offset() <= g.history_size(), "the view points past the history after {:?}", String::from_utf8_lossy(now));
            rest = later;
            if rng.below(4) == 0 {
                poke(&mut rng, &mut state, &mut search);
            }
        }
        if rng.below(10) == 0 {
            state.expire_sync();
        }
        poke(&mut rng, &mut state, &mut search);
        poke(&mut rng, &mut state, &mut search);
        while sent.try_recv().is_ok() {}
        check_wide(&state);
        assert!(state.term.grid().history_size() <= 200);
    }
    draw(&state);
}

#[test]
fn random_input_never_panics() {
    let from = std::env::var("KUBBUR_FUZZ_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let count: u64 = std::env::var("KUBBUR_FUZZ_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    for seed in from..from + count {
        run(seed);
    }
}

#[test]
fn the_scanner_is_the_same_however_the_stream_is_cut() {
    let collect = |chunks: &[&[u8]]| {
        let (mut data, mut marks) = (Vec::new(), Vec::new());
        let mut scanner = Scanner::default();
        for chunk in chunks {
            scanner.feed(chunk, |segment| match segment {
                Segment::Data(d) => data.extend_from_slice(d),
                Segment::Mark(m) => marks.push((data.len(), format!("{m:?}"))),
            });
        }
        (data, marks)
    };
    for seed in 0..60 {
        let mut rng = Rng(seed * 7 + 1);
        let mut stream = Vec::new();
        for _ in 0..30 {
            piece(&mut rng, &mut stream, 5_000);
        }
        // Whatever is held back at the very end is not part of the comparison.
        stream.extend_from_slice(b"\x1b\\\x07 end ");
        let whole = collect(&[&stream]);
        let mut cuts: Vec<usize> = (0..6).map(|_| rng.below(stream.len())).collect();
        cuts.sort();
        let mut parts = Vec::new();
        let mut at = 0;
        for cut in cuts {
            parts.push(&stream[at..cut]);
            at = cut;
        }
        parts.push(&stream[at..]);
        let split = collect(&parts);
        let first = whole.0.iter().zip(&split.0).position(|(a, b)| a != b);
        assert!(split == whole, "seed {seed}: data {} vs {} bytes, first difference {first:?}; marks {:?} vs {:?}", whole.0.len(), split.0.len(), whole.1, split.1);
    }
}

/// A text file with random damage: spans cut or repeated, odd values and odd characters put in.
pub(crate) fn damage(rng: &mut Rng, base: &str) -> String {
    const ODD: &[&str] = &[
        "\"", "'", "\\", "\n", "[", "]", "[[", "]]", "=", "#", "\u{0}", "\u{feff}", "é", "漢", "😀", "\r\n", "99999999999999999999",
        "-1", "nan", "inf", "1e400", "0x", "\"\"\"", "'''", "{", "}", ",", ".", " = ", "%", "~", "\u{202e}", "\\u12", "\t",
        "true", "false", "[[window]]", "[[window.tab]]", "[window]", "\"#zzzzzz\"", "\"#12345\"", "\"+12345\"", "65535", "4294967296",
    ];
    let mut chars: Vec<char> = base.chars().collect();
    for _ in 0..1 + rng.below(6) {
        let at = rng.below(chars.len() + 1);
        match rng.below(6) {
            5 => {
                // Another number in place of one of the numbers.
                let digits: Vec<usize> = (0..chars.len()).filter(|i| chars[*i].is_ascii_digit() && (*i == 0 || !chars[i - 1].is_ascii_digit())).collect();
                if !digits.is_empty() {
                    let start = *rng.pick(&digits);
                    let end = (start..chars.len()).find(|i| !chars[*i].is_ascii_digit()).unwrap_or(chars.len());
                    let number: Vec<char> = rng.pick(&["0", "1", "2", "65535", "65536", "99999999999999999999", "9223372036854775807", "4294967296", "-1", "1e9", "1.5"]).chars().collect();
                    chars.splice(start..end, number);
                }
            },
            0 => {
                let end = (at + rng.below(40)).min(chars.len());
                chars.drain(at..end);
            },
            1 => {
                let end = (at + rng.below(60)).min(chars.len());
                let copy: Vec<char> = chars[at..end].to_vec();
                let to = rng.below(chars.len() + 1);
                chars.splice(to..to, copy);
            },
            2 | 3 => {
                let odd: Vec<char> = rng.pick(ODD).chars().collect();
                chars.splice(at..at, odd);
            },
            _ => chars.truncate(at),
        }
    }
    chars.into_iter().collect()
}

#[test]
fn damaged_config_files_are_refused_or_usable() {
    let base = crate::config::EXAMPLE.replace("# [colors]", "[colors]").replace("# background", "background").replace("# accent", "accent");
    let mut accepted = 0;
    for seed in 0..seeds(300) {
        let mut rng = Rng(seed + 1);
        let text = damage(&mut rng, &base);
        if let Ok(config) = crate::config::Config::parse(&text) {
            accepted += 1;
            config.theme().unwrap();
            let _ = crate::notify::threshold(&config);
            // What start-up does with the numbers.
            let guess = Size { columns: config.window.columns.max(2) as usize, rows: config.window.rows.max(2) as usize };
            assert!(guess.columns * guess.rows <= 2_000_000, "{guess:?} from\n{text}");
        }
    }
    assert!(accepted > 10);
}

#[test]
fn damaged_session_files_are_ignored_or_usable() {
    let tab = |title: &str, dir: &str| crate::config::LaunchTab { title: Some(title.into()), dir: Some(dir.into()), run: vec!["ls".into()] };
    let launch = crate::restore::build(vec![vec![tab("a b", "/tmp/é"), tab("\"q\"", "/")], vec![tab("x", "~/y")]]);
    let base = crate::restore::render(&launch);
    for seed in 0..seeds(300) {
        let mut rng = Rng(seed + 1);
        let text = damage(&mut rng, &base);
        if let Some(launch) = crate::restore::parse(&text) {
            assert!(launch.windows.iter().all(|w| !w.tabs.is_empty() && w.tabs.iter().all(|t| t.run.is_empty())));
        }
        let _ = crate::toml::parse::<crate::config::Launch>(&text);
    }
}

#[test]
fn replies_from_the_ask_tool_become_one_safe_line() {
    const PARTS: &[&str] = &[
        "\x1b", "\x1b[", "\x1b]", "\x1b]0;", "\x1b\\", "\x07", "\u{9b}", "\u{9d}", "\u{9c}", "[", "m", "31", ";", "```", "`", "``", "\\",
        "\n", "\r", "ls", " -l ", "é", "漢", "\u{0}", "\t", "\x7f", "a`", "`a", "\u{85}", "\u{2028}", "\x1bP", "\x1bc", "\x1b(", "😀",
    ];
    for seed in 0..seeds(5000) {
        let mut rng = Rng(seed + 1);
        let reply: String = (0..rng.below(30)).map(|_| *rng.pick(PARTS)).collect();
        if let Some(command) = crate::ask::clean(&reply) {
            assert!(!command.is_empty() && !command.contains(|c: char| c.is_control()), "{reply:?} -> {command:?}");
        }
    }
}

#[test]
fn any_key_encodes_or_is_ignored() {
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    const NAMED: &[NamedKey] = &[
        NamedKey::ArrowLeft, NamedKey::ArrowUp, NamedKey::Home, NamedKey::End, NamedKey::Insert, NamedKey::Delete, NamedKey::PageUp,
        NamedKey::F1, NamedKey::F4, NamedKey::F5, NamedKey::F12, NamedKey::F24, NamedKey::Enter, NamedKey::Tab, NamedKey::Backspace,
        NamedKey::Escape, NamedKey::Space, NamedKey::Shift, NamedKey::Control, NamedKey::Alt, NamedKey::Super,
        NamedKey::Copy, NamedKey::MediaPlay,
    ];
    const TEXT: &[&str] = &["", "a", "é", "漢", "\x1b", "\u{0}", "😀", "ab", "\n", "\x7f", "\u{f700}", "\u{301}", "@", "?", "2", "[", "-"];
    for seed in 0..seeds(5000) {
        let mut rng = Rng(seed + 1);
        let key = if rng.below(2) == 0 { Key::Named(*rng.pick(NAMED)) } else { Key::Character((*rng.pick(TEXT)).into()) };
        let text = (rng.below(2) == 0).then(|| *rng.pick(TEXT));
        let mut mods = ModifiersState::empty();
        for flag in [ModifiersState::SHIFT, ModifiersState::CONTROL, ModifiersState::ALT, ModifiersState::SUPER] {
            if rng.below(2) == 0 {
                mods |= flag;
            }
        }
        let mut mode = TermMode::empty();
        for flag in [TermMode::APP_CURSOR, TermMode::BRACKETED_PASTE, TermMode::ALT_SCREEN] {
            mode.set(flag, rng.below(2) == 0);
        }
        let _ = crate::keys::encode(&key, text, mods, rng.below(2) == 0, mode);
        let pasted: String = (0..rng.below(8)).map(|_| *rng.pick(TEXT)).collect();
        let bytes = crate::keys::paste(&pasted, mode);
        if mode.contains(TermMode::BRACKETED_PASTE) {
            assert_eq!(bytes.iter().filter(|b| **b == 0x1b).count(), 2, "{pasted:?}");
        } else {
            assert!(!bytes.contains(&b'\n'));
        }
    }
}

/// How many seeds to run: `fallback`, or KUBBUR_FUZZ_SEEDS where more is wanted.
fn seeds(fallback: u64) -> u64 {
    std::env::var("KUBBUR_FUZZ_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(fallback)
}
