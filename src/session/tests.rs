//! Drives a real zsh through a real PTY.

use std::time::Duration;

use alacritty_terminal::index::Line;

use super::*;
use crate::blocks::{block_at, output_text, range};

const SIZE: Size = Size { columns: 60, rows: 12 };

struct Shell {
    session: Session,
}

impl Shell {
    /// `rc` becomes the user's .zshrc in a throwaway home directory.
    fn start(name: &str, rc: &str, history: &str, run: &[&str]) -> Self {
        let home = std::env::temp_dir().join(format!("kubbur-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".zshrc"), format!("PS1='%% '\nHISTFILE=~/.hist HISTSIZE=100\nfc -R\n{rc}")).unwrap();
        std::fs::write(home.join(".hist"), history).unwrap();
        let mut config = Config::default();
        // Set HOME for the shell only, since the test process shares its environment.
        config.shell.program = "/usr/bin/env".into();
        config.shell.args = vec![format!("HOME={}", home.display()), "zsh".into(), "-i".into()];
        let run = run.iter().map(|s| s.to_string()).collect();
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: Some(home), run };
        Self { session: Session::spawn(&config, spawn, |_| {}).unwrap() }
    }

    fn wait(&self, what: &str, ready: impl Fn(&State) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !ready(&self.session.state.lock()) {
            if Instant::now() > deadline {
                panic!("timed out waiting for {what}; screen:\n{}", screen(&self.session.state.lock()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_prompt(&self, id: u64) {
        self.wait(&format!("prompt {id}"), |s| {
            s.blocks.last().is_some_and(|b| b.id == id) && s.blocks.at_prompt() && screen(s).trim_end().ends_with('%')
        });
    }

    fn run(&self, command: &str, next: u64) {
        self.session.write(format!("{command}\r"));
        self.wait_prompt(next);
    }
}

fn screen(state: &State) -> String {
    let term = &state.term;
    let start = alacritty_terminal::index::Point::new(term.topmost_line(), alacritty_terminal::index::Column(0));
    let end = alacritty_terminal::index::Point::new(term.bottommost_line(), term.last_column());
    term.bounds_to_string(start, end)
}

#[test]
fn commands_become_blocks() {
    let shell = Shell::start("blocks", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("echo hello; echo world", 1);
    shell.run("(exit 3)", 2);
    shell.run("", 3);
    shell.run("printf 'no newline'", 4);

    let state = shell.session.state.lock();
    let first = state.blocks.get(0).unwrap();
    assert_eq!(first.command.as_deref(), Some("echo hello; echo world"));
    assert_eq!(first.exit, Some(0));
    assert!(first.duration.is_some());
    assert_eq!(output_text(&state.term, 0).unwrap(), "hello\nworld");

    assert_eq!(state.blocks.get(1).unwrap().exit, Some(3));
    assert_eq!(output_text(&state.term, 1).unwrap(), "");
    // Pressing Enter on an empty prompt runs nothing.
    assert!(state.blocks.get(2).unwrap().command.is_none());
    assert!(output_text(&state.term, 3).unwrap().starts_with("no newline"));
}

#[test]
fn blocks_survive_scrolling_and_resizing() {
    let mut shell = Shell::start("reflow", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("print -r -- ${(l:100::x:)}", 1);
    shell.run("seq 1 40", 2);

    let long = "x".repeat(100);
    let numbers = (1..=40).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
    for columns in [60, 25, 90, 60] {
        shell.session.resize(Size { columns, rows: 12 }, (8, 16));
        std::thread::sleep(Duration::from_millis(150));
        let state = shell.session.state.lock();
        assert_eq!(output_text(&state.term, 0).unwrap(), long, "at {columns} columns");
        assert_eq!(output_text(&state.term, 1).unwrap(), numbers, "at {columns} columns");
        let r = range(&state.term, 1).unwrap();
        assert_eq!(block_at(&state.term, r.end), Some(1));
        assert_eq!(block_at(&state.term, Line(r.start.0 - 1)), Some(0));
    }
}

#[test]
fn works_with_a_customised_prompt() {
    // Two-line prompt, set by a precmd hook, as Starship and friends do.
    let rc = "f() { PS1=$'\\ndir\\n%% ' }; precmd_functions+=(f)";
    let shell = Shell::start("prompt", rc, "", &[]);
    shell.wait_prompt(0);
    shell.run("false", 1);
    shell.run("echo ok", 2);
    let state = shell.session.state.lock();
    assert_eq!(state.blocks.get(0).unwrap().exit, Some(1));
    assert_eq!(output_text(&state.term, 1).unwrap(), "ok");
}

#[test]
fn launch_commands_run_one_per_prompt() {
    let shell = Shell::start("launch", "", "", &["cd /tmp", "echo from $PWD"]);
    shell.wait_prompt(2);
    let state = shell.session.state.lock();
    assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some("cd /tmp"));
    assert_eq!(output_text(&state.term, 1).unwrap(), "from /tmp");
    assert_eq!(state.cwd.as_deref(), Some(std::path::Path::new("/tmp")));
}

#[test]
fn history_is_suggested_and_accepted() {
    let shell = Shell::start("suggest", "", "echo rsync -av [a] host:b\n", &[]);
    shell.wait_prompt(0);
    shell.session.write("echo rs");
    shell.wait("suggestion", |s| screen(s).contains("% echo rsync -av [a] host:b"));
    // Not accepted: only what was typed runs.
    shell.run("", 1);
    {
        let state = shell.session.state.lock();
        assert_eq!(state.blocks.get(0).unwrap().command.as_deref(), Some("echo rs"));
        assert_eq!(output_text(&state.term, 0).unwrap(), "rs");
        assert!(!screen(&state).contains("host:b"), "ghost text left behind");
    }
    shell.session.write("echo rsy");
    shell.wait("suggestion", |s| screen(s).contains("% echo rsync -av [a] host:b"));
    shell.session.write("\x1b[C");
    shell.run("", 2);
    let state = shell.session.state.lock();
    assert_eq!(state.blocks.get(1).unwrap().command.as_deref(), Some("echo rsync -av [a] host:b"));
}

#[test]
fn full_screen_programs_leave_blocks_intact() {
    let shell = Shell::start("alt", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("printf '\\e[?1049h\\e[2Jinside\\e[?1049l'", 1);
    shell.run("echo after", 2);
    let state = shell.session.state.lock();
    assert!(!state.alt_screen());
    assert_eq!(output_text(&state.term, 1).unwrap(), "after");
}

#[test]
fn closing_ends_the_running_program() {
    let shell = Shell::start("close", "", "", &[]);
    shell.wait_prompt(0);
    shell.session.write("echo pid=$$; exec 3>&1; sleep 4321\r");
    shell.wait("sleep", |s| s.blocks.last().is_some_and(|b| b.is_running()) && screen(s).contains("\npid="));
    std::thread::sleep(Duration::from_millis(200));
    let running = || {
        let out = std::process::Command::new("pgrep").args(["-f", "^sleep 4321"]).output().unwrap();
        !out.stdout.is_empty()
    };
    assert!(running());
    let state = Arc::downgrade(&shell.session.state);
    drop(shell);
    let deadline = Instant::now() + Duration::from_secs(5);
    while running() || state.upgrade().is_some() {
        assert!(Instant::now() < deadline, "still running: {}, state kept: {}", running(), state.upgrade().is_some());
        std::thread::sleep(Duration::from_millis(20));
    }
}
