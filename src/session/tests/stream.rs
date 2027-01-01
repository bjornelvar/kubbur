//! What the marks in a stream make of it, without a shell: the bytes are written here the way
//! the integration sends them.

use super::*;
use crate::blocks::{Blocks, cell_tag, row_tag};
use crate::osc::Source;
use crate::session::fuzz::{Rng, seeds};

const PROMPT: &str = "\x1b]133;A;kubbur=local\x07% \x1b]133;B\x07";
const FAR_PROMPT: &str = "\x1b]133;A;kubbur=Linux/bash\x07far$ \x1b]133;B\x07";

/// A command typed, run and ended, without the prompt after it.
fn ran(command: &str, output: &str, exit: i32) -> String {
    format!("{}{output}\x1b]133;D;{exit};kubbur=local\x07", started(command))
}

fn started(command: &str) -> String {
    let sent = command.replace('%', "%25").replace('\n', "%0a");
    format!("{}\r\n\x1b]133;C;cmdline_url={sent}\x07", command.replace('\n', "\r\n"))
}

fn state_of(size: Size, history: usize, input: &str) -> State {
    let listener = Listener::new(std::sync::mpsc::channel().0, Arc::new(|_| {}));
    let mut state = State::new(size, history, listener, Vec::new());
    state.advance(input.as_bytes());
    state
}

fn state(input: &str) -> State {
    state_of(SIZE, 1000, input)
}

type Told = (Option<String>, Option<i32>, bool, String);

/// Of every block: its command, how it ended, whether it runs, and its output.
fn told(state: &State) -> Vec<Told> {
    let blocks = (0..).map_while(|id| state.blocks.get(id));
    blocks.map(|b| (b.command.clone(), b.exit, b.is_running(), output_text(&state.term, b.id).unwrap_or_default())).collect()
}

fn block(command: &str, exit: i32, output: &str) -> Told {
    (Some(command.into()), Some(exit), false, output.into())
}

fn empty() -> Told {
    (None, None, false, String::new())
}

#[test]
fn a_session_from_its_marks() {
    let input = [PROMPT, &ran("ls", "a\r\nb\r\n", 0), PROMPT, "\r\n", PROMPT, &ran("echo 50%\necho x", "50%\r\nx\r\n", 2), PROMPT].concat();
    let state = state(&input);
    assert_eq!(told(&state), [block("ls", 0, "a\nb"), empty(), block("echo 50%\necho x", 2, "50%\nx"), empty()]);
    let ranges: Vec<_> = (0..4).map(|id| range(&state.term, id).unwrap()).map(|r| (r.start.0, r.output.0, r.end.0)).collect();
    // The last one has all that is left of the screen.
    assert_eq!(ranges, [(0, 1, 2), (3, 4, 3), (4, 6, 7), (8, 9, 11)]);
    let at: Vec<_> = (0..12).map(|line| block_at(&state.term, Line(line)).unwrap()).collect();
    assert_eq!(at, [0, 0, 0, 1, 2, 2, 2, 2, 3, 3, 3, 3]);
    assert!(state.blocks.at_prompt());
}

#[test]
fn a_prompt_gets_a_row_of_its_own() {
    // zsh sees to it itself, bash does not.
    let printf = "printf x\r\n\x1b]133;C;cmdline_url=printf x\x07x\x1b]133;D;0\x07";
    let state = state(&[FAR_PROMPT, printf, FAR_PROMPT, "ls"].concat());
    assert_eq!(told(&state), [block("printf x", 0, "x"), empty()]);
    assert_eq!(screen(&state).trim_end(), "far$ printf x\nx\nfar$ ls");
    // Also when the output just fills the row.
    let state = self::state(&[FAR_PROMPT, &printf.replace("\x07x", &format!("\x07{}", "x".repeat(60))), FAR_PROMPT].concat());
    assert_eq!(told(&state), [block("printf x", 0, &"x".repeat(60)), empty()]);
}

#[test]
fn a_command_is_running_until_its_end() {
    let mut state = state(&[PROMPT, &started("make")].concat());
    assert_eq!(told(&state), [(Some("make".into()), None, true, String::new())]);
    assert!(!state.blocks.at_prompt());
    state.advance(b"half");
    assert_eq!(output_text(&state.term, 0).unwrap(), "half");
    state.advance(b"\r\n\x1b]133;D;0;kubbur=local\x07");
    assert_eq!(told(&state), [block("make", 0, "half")]);
    // It has ended, but there is no prompt to type at yet.
    assert!(!state.blocks.at_prompt());
}

#[test]
fn marks_out_of_order_do_no_harm() {
    let start = "\x1b]133;C;cmdline_url=x\x07";
    for (input, want) in [
        // Nothing to start or to end.
        ("", vec![]),
        ("\x1b]133;B\x07a", vec![]),
        ("\x1b]133;C\x07a", vec![]),
        ("\x1b]133;D;1\x07a", vec![]),
        // The end of a command that did not start.
        (&[PROMPT, "\x1b]133;D;1;kubbur=local\x07"].concat(), vec![empty()]),
        // Started twice: the first counts.
        (&[PROMPT, start, "\x1b]133;C;cmdline_url=y\x07"].concat(), vec![(Some("x".into()), None, true, String::new())]),
        // Ended twice: the first counts.
        (&[PROMPT, start, "\x1b]133;D;1;kubbur=local\x07\x1b]133;D;2;kubbur=local\x07"].concat(), vec![block("x", 1, "")]),
        // No number, or none that fits.
        (&[PROMPT, start, "\x1b]133;D;abc;kubbur=local\x07"].concat(), vec![(Some("x".into()), None, false, String::new())]),
        (&[PROMPT, start, "\x1b]133;D;;kubbur=local\x07"].concat(), vec![(Some("x".into()), None, false, String::new())]),
        (&[PROMPT, start, "\x1b]133;D;99999999999;kubbur=local\x07"].concat(), vec![(Some("x".into()), None, false, String::new())]),
        (&[PROMPT, start, "\x1b]133;D;-1;kubbur=local\x07"].concat(), vec![block("x", -1, "")]),
        // A prompt that is ready while a command runs is some other program's.
        (&[PROMPT, start, "\x1b]133;B\x07a"].concat(), vec![(Some("x".into()), None, true, String::new())]),
    ] {
        assert_eq!(told(&state(input)), want, "{input:?}");
    }
}

#[test]
fn a_shell_inside_a_command_has_blocks_of_its_own() {
    let far = |command: &str, output: &str, exit: i32| format!("{command}\r\n\x1b]133;C;cmdline_url={command}\x07{output}\x1b]133;D;{exit}\x07");
    let mut state = state(&[PROMPT, &started("ssh pi"), "Welcome\r\n", FAR_PROMPT, &far("ls", "x\r\n", 0), FAR_PROMPT].concat());
    assert_eq!(state.blocks.parent().unwrap().id, 0);
    assert_eq!((state.blocks.remote(), state.blocks.shell()), (Some("Linux/bash"), Some("bash")));
    assert_eq!(told(&state), [(Some("ssh pi".into()), None, true, "Welcome".into()), block("ls", 0, "x"), empty()]);

    // It goes away in the middle of a command, and the one it ran in gets the exit code.
    state.advance("sleep 9\r\n\x1b]133;C;cmdline_url=sleep 9\x07Connection closed.\r\n\x1b]133;D;255;kubbur=local\x07".as_bytes());
    assert_eq!(told(&state)[2], (Some("sleep 9".into()), None, false, "Connection closed.".into()));
    assert_eq!(told(&state)[0], block("ssh pi", 255, "Welcome"));
    state.advance(PROMPT.as_bytes());
    assert!(state.blocks.parent().is_none() && state.blocks.remote().is_none());
    assert_eq!(state.blocks.shell(), Some("zsh"));
}

#[test]
fn shells_in_shells_still_belong_to_the_first_command() {
    let far = |name: &str| format!("\x1b]133;A;kubbur={name}\x07$ \x1b]133;B\x07");
    let run = |command: &str| format!("{command}\r\n\x1b]133;C;cmdline_url={command}\x07");
    let input = [PROMPT, &started("ssh a"), &far("Linux/bash"), &run("ssh b"), &far("Darwin/zsh")].concat();
    let state = state(&input);
    assert_eq!(state.blocks.parent().unwrap().command.as_deref(), Some("ssh a"));
    assert_eq!((state.blocks.remote(), state.blocks.shell()), (Some("Darwin/zsh"), Some("zsh")));
}

#[test]
fn a_shell_that_says_nothing_of_itself_is_not_taken_for_ours() {
    // Another program's integration, such as fish comes with.
    let state = state("\x1b]133;A\x07> \x1b]133;B\x07");
    assert_eq!((state.blocks.shell(), state.blocks.remote()), (None, None));
    // Names that could be more than a name.
    for name in ["a b", "x;y\"", "þ", "$(ls)"] {
        let state = self::state(&format!("\x1b]133;A;kubbur={name}\x07"));
        let remote = state.blocks.remote().unwrap_or("none");
        assert!(["none", "x"].contains(&remote), "{name}: {remote}");
    }
}

#[test]
fn a_command_that_is_not_told_is_read_off_the_screen() {
    let cases = [
        ("ls -la", "ls -la"),
        ("  spaces  around  ", "spaces  around"),
        ("echo 日本 þ e\u{301}", "echo 日本 þ e"),
        ("", ""),
    ];
    for (typed, want) in cases {
        let state = state(&[FAR_PROMPT, typed, "\r\n\x1b]133;C\x07out\r\n"].concat());
        assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some(want), "{typed:?}");
    }
    // Over more than one row.
    let long = "word ".repeat(40);
    let state = state(&[FAR_PROMPT, &long, "\r\n\x1b]133;C\x07"].concat());
    assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some(long.trim()));
    // Lines of their own stay that.
    let state = self::state(&[FAR_PROMPT, "for x in a\r\ndo echo $x\r\ndone", "\r\n\x1b]133;C\x07"].concat());
    assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some("for x in a\ndo echo $x\ndone"));
    // Drawn twice, as after a resize: what was typed is in the second.
    let again = "\r\x1b[Kfar$ \x1b]133;B\x07";
    let state = self::state(&[FAR_PROMPT, "old", again, "new\r\n\x1b]133;C\x07"].concat());
    assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some("new"));
}

#[test]
fn queued_commands_go_one_to_a_prompt() {
    let (writer, sent) = std::sync::mpsc::channel();
    let listener = Listener::new(writer, Arc::new(|_| {}));
    let mut state = State::new(SIZE, 100, listener, vec!["one".into(), "two".into()]);
    let typed = || sent.try_iter().map(|out| match out {
        Out::Input(bytes) => String::from_utf8(bytes).unwrap(),
        Out::Reply(_) => panic!("a reply"),
    }).collect::<Vec<_>>();
    state.advance(b"\x1b]133;A;kubbur=local\x07% ");
    assert!(typed().is_empty(), "before the prompt is ready");
    state.advance(b"\x1b]133;B\x07");
    assert_eq!(typed(), ["one\r"]);
    // The same prompt drawn again.
    state.advance(b"\r% \x1b]133;B\x07");
    assert!(typed().is_empty());
    state.advance([&started("one"), "\x1b]133;B\x07"].concat().as_bytes());
    assert!(typed().is_empty(), "while it runs");
    state.advance(["\x1b]133;D;1;kubbur=local\x07", PROMPT].concat().as_bytes());
    assert_eq!(typed(), ["two\r"]);
    state.advance([&ran("two", "", 0), PROMPT].concat().as_bytes());
    assert!(typed().is_empty());
}

#[test]
fn a_new_folder_is_told_once() {
    let notes = Arc::new(AtomicUsize::new(0));
    let count = notes.clone();
    let listener = Listener::new(std::sync::mpsc::channel().0, Arc::new(move |notice| {
        count.fetch_add(matches!(notice, Notice::Cwd(_)) as usize, Ordering::Relaxed);
    }));
    let mut state = State::new(SIZE, 100, listener, Vec::new());
    for (folder, times) in [("/a", 1), ("/a", 1), ("/b%20c", 2), ("/b c", 2), ("/a", 3)] {
        state.advance(format!("\x1b]7;file://{folder}\x07").as_bytes());
        assert_eq!(notes.load(Ordering::Relaxed), times, "{folder}");
    }
    assert_eq!(state.cwd.as_deref(), Some(std::path::Path::new("/a")));
    // One on another machine is not ours.
    state.advance(b"\x1b]7;file://pi/home\x07");
    assert_eq!(state.cwd.as_deref(), Some(std::path::Path::new("/a")));
}

#[test]
fn clearing_forgets_the_history_only_when_asked_to() {
    let lines = "line\r\n".repeat(30);
    let clear = "\x1b[H\x1b[2J";
    let full = [PROMPT, &ran("seq", &lines, 0), PROMPT].concat();
    let mut kept = state(&full);
    assert!(kept.term.grid().history_size() > 0);

    // As Cmd+K does it: drop what there is, then what the shell clears.
    kept.term.clear_history();
    kept.drop_history_on_clear();
    kept.advance([clear, "% "].concat().as_bytes());
    assert_eq!((kept.term.grid().history_size(), screen(&kept).trim_end()), (0, "%"));
    // Once.
    kept.advance(lines.as_bytes());
    assert!(kept.term.grid().history_size() > 0);

    // The shell did not clear, and then a command runs: its output is not to be lost.
    let mut state = state(PROMPT);
    state.drop_history_on_clear();
    state.advance((started("seq") + &lines).as_bytes());
    assert!(state.term.grid().history_size() > 0);
}

#[test]
fn keys_move_the_cursor_in_the_shells_that_are_known() {
    let click = |input: &str, column: usize| {
        let keys = state(input).move_cursor(Point::new(Line(0), Column(column)));
        keys.map(|keys| String::from_utf8(keys).unwrap())
    };
    let typed = |prompt: &str| [prompt, "abcdef"].concat();
    // "% " is two columns and "far$ " five, so the cursor is at 8 and at 11.
    assert_eq!(click(&typed(PROMPT), 4).as_deref(), Some("\x1b[7991;-4~"));
    assert_eq!(click(&[&typed(PROMPT), "\x1b[4D"].concat(), 6).as_deref(), Some("\x1b[7991;2~"));
    assert_eq!(click(&typed(FAR_PROMPT), 9).as_deref(), Some("\x1b[D\x1b[D"));
    assert_eq!(click(&[&typed(FAR_PROMPT), "\x1b[4D"].concat(), 9).as_deref(), Some("\x1b[C\x1b[C"));
    assert_eq!(click(&[&typed(FAR_PROMPT), "\x1b[?1h"].concat(), 9).as_deref(), Some("\x1bOD\x1bOD"));
    assert_eq!(click(&[&typed(FAR_PROMPT), "\x1b[?1h\x1b[4D"].concat(), 9).as_deref(), Some("\x1bOC\x1bOC"));
    // The cursor is there already.
    assert_eq!(click(&typed(PROMPT), 8), None);
    // Nothing typed, a command that runs, another screen, a prompt that is not ready, another shell.
    assert_eq!(click(PROMPT, 1), None);
    assert_eq!(click(&[PROMPT, &started("abcdef")].concat(), 4), None);
    assert_eq!(click(&[&typed(PROMPT), "\x1b[?1049h"].concat(), 4), None);
    assert_eq!(click("\x1b]133;A;kubbur=local\x07% abc", 3), None);
    assert_eq!(click("\x1b]133;A\x07> \x1b]133;B\x07abcdef", 4), None);
    assert_eq!(click("\x1b]133;A;kubbur=Linux/fish\x07> \x1b]133;B\x07abcdef", 4), None);
}

#[test]
fn cat_that_is_stopped_gives_the_screen_back() {
    // No end of the numbers, only the next mark: what follows has none.
    let state = state(&[PROMPT, &started("cat f"), "\x1b]133;N;2\x07one\r\ntw", "\x1b]133;D;130;kubbur=local\x07", PROMPT, &ran("echo x", "x\r\n", 0), PROMPT].concat());
    assert_eq!(crate::blocks::without_icons(&output_text(&state.term, 0).unwrap()), "one\ntw");
    assert_eq!(output_text(&state.term, 1).unwrap(), "x");
    assert!(state.numbers.is_none());
}

#[test]
fn old_blocks_are_forgotten_and_new_ones_found() {
    let mut blocks = Blocks::default();
    for id in 0..20_010 {
        assert_eq!(blocks.begin(Source::Local), id);
        blocks.start_command(id.to_string());
        assert_eq!(blocks.finish_command(Some(1), Source::Local), Some(id));
    }
    assert!(blocks.get(9).is_none() && blocks.get(20_010).is_none());
    for id in [10, 11, 20_009] {
        assert_eq!(blocks.get(id).unwrap().command, Some(id.to_string()));
    }
}

/// A session made up of commands, and what there should be of each.
fn made_up(rng: &mut Rng) -> (String, Vec<Told>) {
    // No tabs: one that a resize has moved is copied with some of the spaces it skipped.
    const WORDS: &[&str] = &["a", "word", "日本", "það", "a longer piece of text", "\x1b[31mred\x1b[0m", "50%"];
    let plain = |text: &str| text.replace("\x1b[31m", "").replace("\x1b[0m", "");
    let (mut input, mut want) = (String::new(), Vec::new());
    let mut inside = false;
    for _ in 0..1 + rng.below(12) {
        input += if inside { FAR_PROMPT } else { PROMPT };
        let command = (0..1 + rng.below(4)).map(|_| *rng.pick(&["ls", "-la", "echo", "þ", "a/long/path/to/some/file", "'%'"])).collect::<Vec<_>>().join(" ");
        let lines: Vec<String> = (0..rng.below(6)).map(|_| (0..rng.below(4)).map(|_| *rng.pick(WORDS)).collect::<Vec<_>>().join(" ")).collect();
        let output = lines.iter().map(|line| format!("{line}\r\n")).collect::<String>();
        let text = plain(&lines.join("\n")).trim_end().to_string();
        let exit = rng.below(3) as i32;
        let who = if inside { "" } else { ";kubbur=local" };
        let sent = format!("{command}\r\n\x1b]133;C;cmdline_url={}\x07", command.replace('%', "%25"));
        match rng.below(8) {
            0 => {
                input += "\r\n";
                want.push(empty());
            },
            1 if !inside => {
                input += &(sent + &output);
                want.push((Some(command), None, true, text));
                inside = true;
            },
            2 if inside => {
                // The far end goes, and with it the command that it was running.
                input += &format!("{sent}{output}\x1b]133;D;{exit};kubbur=local\x07");
                want.push((Some(command), None, false, text));
                let parent = want.iter_mut().rev().find(|told| told.2).unwrap();
                (parent.1, parent.2) = (Some(exit), false);
                inside = false;
            },
            _ => {
                input += &format!("{sent}{output}\x1b]133;D;{exit}{who}\x07");
                want.push((Some(command), Some(exit), false, text));
            },
        }
    }
    input += if inside { FAR_PROMPT } else { PROMPT };
    want.push(empty());
    (input, want)
}

#[test]
fn every_block_is_found_again_at_any_size() {
    for seed in 1..=seeds(300) {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let (input, want) = made_up(&mut rng);
        let size = |rng: &mut Rng| Size { columns: 4 + rng.below(80), rows: 3 + rng.below(20) };
        let mut state = state_of(size(&mut rng), 10_000, "");
        let mut rest = input.as_bytes();
        while !rest.is_empty() {
            let (now, later) = rest.split_at((1 + rng.below(200)).min(rest.len()));
            state.advance(now);
            rest = later;
        }
        for turn in 0..4 {
            assert_eq!(told(&state), want, "seed {seed}, turn {turn}, {:?}", state.term.columns());
            let term = &state.term;
            // The rows are divided among the blocks, with nothing between them and nothing twice.
            let ranges: Vec<_> = (0..want.len() as u64).map(|id| range(term, id).unwrap()).collect();
            assert_eq!(ranges.last().unwrap().end, term.bottommost_line(), "seed {seed}");
            for (id, pair) in ranges.windows(2).enumerate() {
                assert_eq!(pair[0].end + 1, pair[1].start, "seed {seed}, block {id}");
            }
            for (id, r) in ranges.iter().enumerate() {
                assert!(r.start < r.output, "seed {seed}, block {id}: {r:?}");
                for line in r.start.0..=r.end.0 {
                    assert_eq!(block_at(term, Line(line)), Some(id as u64), "seed {seed}, line {line}");
                    assert!(line < r.output.0 || row_tag(term, Line(line)).is_none(), "seed {seed}, line {line}");
                }
            }
            // Stepping back from the prompt and on again passes each that has a command.
            let with_command: Vec<u64> = (0..).zip(&want).filter(|(_, told)| told.0.is_some()).map(|(id, _)| id).collect();
            let step = |from, back| neighbour(term, &state.blocks, from, back);
            let mut back: Vec<u64> = std::iter::successors(step(None, true), |id| step(Some(*id), true).filter(|next| next != id)).collect();
            let on: Vec<u64> = std::iter::successors(with_command.first().copied(), |id| step(Some(*id), false)).collect();
            back.reverse();
            assert_eq!((&back, &on), (&with_command, &with_command), "seed {seed}");
            for id in with_command {
                let (command, _, _, output) = &want[id as usize];
                let copied = copy_text(term, state.blocks.get(id).unwrap()).unwrap();
                let both = [command.as_deref().unwrap(), output].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
                assert_eq!(copied, both, "seed {seed}");
            }
            state.resize(size(&mut rng));
        }
    }
}

#[test]
fn a_state_is_the_same_however_the_stream_is_cut() {
    // The marks act on the screen, so here it is the cells with their tags that are compared.
    const PARTS: &[&str] = &[
        "\x1b]133;A;kubbur=local\x07", "\x1b]133;A;kubbur=Linux/bash\x1b\\", "\x1b]133;B\x07", "\x1b]133;C;cmdline_url=ls%20\x07", "\x1b]133;C\x07",
        "\x1b]133;D;0;kubbur=local\x07", "\x1b]133;D;1\x07", "\x1b]133;N;12\x07", "\x1b]133;N\x07", "\x1b]7;file:///tmp\x07",
        "\x1b[?2026h", "\x1b[?2026l", "\x1b[?1049h", "\x1b[?1049l", "\x1b[2J", "\x1b[H", "\x1b[31m", "\x1b[0m", "\x1b[K", "\x1b[3A", "\x1b[5C",
        "text", "some more text", "日本", "e\u{301}", "\t", "\r\n", "\r\n", "\n", "\r", "\u{8}", "\x1b]0;title\x07", "\x1b]8;;http://a.b\x07", "\x1b]8;;\x07",
    ];
    for seed in 1..=seeds(300) {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let input: String = (0..rng.below(120)).map(|_| *rng.pick(PARTS)).collect();
        let size = Size { columns: 4 + rng.below(40), rows: 3 + rng.below(10) };
        let look = |chunks: &mut dyn Iterator<Item = &[u8]>| {
            let mut state = state_of(size, 50, "");
            chunks.for_each(|chunk| state.advance(chunk));
            state.expire_sync();
            let grid = state.term.grid();
            let lines = (state.term.topmost_line().0..=state.term.bottommost_line().0).map(|line| grid[Line(line)].cells());
            let cells: Vec<_> = lines.flatten().map(|cell| (cell.c, cell.fg, cell.marks().to_vec(), cell_tag(cell))).collect();
            let blocks: Vec<_> = (0..).map_while(|id| state.blocks.get(id)).map(|b| (b.command.clone(), b.exit, b.is_running())).collect();
            (cells, grid.cursor.point, blocks, state.cwd.clone())
        };
        let whole = look(&mut std::iter::once(input.as_bytes()));
        let bytes = look(&mut input.as_bytes().chunks(1));
        let some = look(&mut input.as_bytes().chunks(2 + rng.below(30)));
        for (name, other) in [("bytes", bytes), ("chunks", some)] {
            assert!((&whole.1, &whole.2, &whole.3) == (&other.1, &other.2, &other.3), "seed {seed}, {name}: {:?}\n{:?}\n{input:?}", (&whole.1, &whole.2), (&other.1, &other.2));
            let at = whole.0.iter().zip(&other.0).position(|(a, b)| a != b);
            assert!(at.is_none() && whole.0.len() == other.0.len(), "seed {seed}, {name}: cell {at:?}\n{input:?}");
        }
    }
}
