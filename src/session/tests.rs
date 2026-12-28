//! Drives a real zsh through a real PTY.

use std::sync::Mutex;
use std::time::Duration;

use alacritty_terminal::index::Line;

use super::*;
use crate::blocks::{block_at, output_text, range};

const SIZE: Size = Size { columns: 60, rows: 12 };

struct Shell {
    session: Session,
    notes: Arc<Mutex<Vec<Note>>>,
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
        config.notify_after = 1;
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: Some(home), run };
        let notes = Arc::new(Mutex::new(Vec::new()));
        let sink = notes.clone();
        let notify = move |notice| {
            if let Notice::Finished(note) = notice {
                sink.lock().unwrap().push(note);
            }
        };
        Self { session: Session::spawn(&config, spawn, notify).unwrap(), notes }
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

/// Starts a shell with a stand-in for ssh that "logs in" to another home
/// directory on this machine, running what it is given the way sshd would.
fn with_ssh(name: &str, remote_shell: &str, remote_rc: &str) -> Shell {
    let shell = with_ssh_and_launch(name, remote_shell, remote_rc, &[]);
    shell.wait_prompt(0);
    shell
}

fn with_ssh_and_launch(name: &str, remote_shell: &str, remote_rc: &str, run: &[&str]) -> Shell {
    let rc = format!(
        r#"path=(~/bin $path); mkdir -p ~/bin ~/far
cat > ~/bin/ssh <<'EOF'
#!/bin/bash
[[ $1 == -G ]] && {{ echo "user me"; echo "remotecommand none"; exit; }}
echo "$#" >> ~/calls
[[ $1 == -t ]] && shift
[[ $1 == -p ]] && shift 2
shift
cd ~/far; export HOME=$PWD SHELL={remote_shell} TMPDIR=$PWD
unset HISTFILE ZDOTDIR
{remote_shell} -c "$1"
code=$?
echo "Connection closed."
exit $code
EOF
chmod +x ~/bin/ssh; rehash
cat > ~/far/.profile <<'EOF'
{remote_rc}
EOF
cp ~/far/.profile ~/far/.zshrc
"#
    );
    Shell::start(name, &rc, "", run)
}

fn command(shell: &Shell, id: u64) -> (String, Option<i32>, String) {
    let state = shell.session.state.lock();
    let block = state.blocks.get(id).unwrap();
    (block.command.clone().unwrap_or_default(), block.exit, output_text(&state.term, id).unwrap())
}

#[test]
fn ssh_sessions_have_blocks_with_bash() {
    let shell = with_ssh("ssh-bash", "/bin/bash", "PS1='far% '; greeting=hi; HISTCONTROL=ignoreboth");
    shell.run("ssh -p 22 pi", 1);
    shell.run("echo $greeting $0; false", 2);
    shell.run("echo $?", 3);
    // Neither of these gets a new history entry.
    shell.run("echo $?", 4);
    shell.run(" echo 'secret   100%'", 5);
    shell.run("ls -A", 6);
    {
        let state = shell.session.state.lock();
        assert_eq!(state.blocks.remote(), Some("Linux/bash"));
        assert_eq!(state.blocks.parent().unwrap().command.as_deref(), Some("ssh -p 22 pi"));
        assert!(state.blocks.parent().unwrap().is_running());
        // A new tab opens on this machine, so the far side's folder must not leak in.
        assert!(!state.cwd.as_ref().unwrap().ends_with("far"));
    }
    shell.run("exit 7", 7);

    assert_eq!(command(&shell, 1), ("echo $greeting $0; false".into(), Some(1), "hi /bin/bash".into()));
    assert_eq!(command(&shell, 2), ("echo $?".into(), Some(0), "1".into()));
    assert_eq!(command(&shell, 3), ("echo $?".into(), Some(0), "0".into()));
    assert_eq!(command(&shell, 4), ("echo 'secret   100%'".into(), Some(0), "secret   100%".into()));
    let leftovers = command(&shell, 5).2;
    assert!(!leftovers.contains("kubbur."), "temporary files left behind: {leftovers}");
    assert_eq!(command(&shell, 0).1, Some(7));
    let state = shell.session.state.lock();
    assert!(state.blocks.parent().is_none() && state.blocks.remote().is_none());
}

#[test]
fn ssh_sessions_have_blocks_with_zsh() {
    let shell = with_ssh("ssh-zsh", "/bin/zsh", "PS1='far%% '; greeting=hi");
    shell.run("ssh pi", 1);
    shell.run("echo $greeting; false", 2);
    shell.run("ls -A", 3);
    assert_eq!(shell.session.state.lock().blocks.remote(), Some("Linux/zsh"));
    shell.run("exit", 4);
    assert_eq!(command(&shell, 1), ("echo $greeting; false".into(), Some(1), "hi".into()));
    let leftovers = command(&shell, 2).2;
    assert!(!leftovers.contains("kubbur."), "temporary files left behind: {leftovers}");
    assert_eq!(command(&shell, 0).1, Some(0));
}

#[test]
fn ssh_falls_back_to_a_plain_login() {
    let shell = with_ssh("ssh-sh", "/bin/sh", "PS1='far% '");
    shell.session.write("ssh pi\recho plain $((40 + 2))\r");
    shell.wait("plain shell", |s| screen(s).contains("plain 42"));
    shell.run("exit", 1);
    assert_eq!(command(&shell, 0).0, "ssh pi");
}

#[test]
fn other_uses_of_ssh_are_left_alone() {
    let shell = with_ssh("ssh-other", "/bin/sh", "");
    let uses = ["ssh pi uptime", "ssh -N pi", "ssh -T pi", "echo x | ssh pi", "ssh -W a:1 pi", "ssh pi -p 22 -t uptime"];
    for (i, command) in uses.iter().enumerate() {
        shell.run(command, i as u64 + 1);
    }
    // The stand-in logs how many arguments it got; ours would add "-t" and the script.
    shell.run("cat ~/calls", uses.len() as u64 + 1);
    let given: Vec<String> = uses.iter().map(|u| u.rsplit("| ").next().unwrap().split(' ').skip(1).count().to_string()).collect();
    assert_eq!(command(&shell, uses.len() as u64).2, given.join("\n"));
}

#[test]
fn launch_commands_continue_inside_ssh() {
    let shell = with_ssh_and_launch("ssh-launch", "/bin/bash", "PS1='far% '", &["ssh pi", "echo on ${PWD##*/}"]);
    shell.wait_prompt(2);
    assert_eq!(command(&shell, 1), ("echo on ${PWD##*/}".into(), Some(0), "on far".into()));
}

#[test]
fn slow_commands_are_announced_once() {
    let shell = Shell::start("notes", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("echo quick", 1);
    shell.run("sleep 1.1", 2);
    shell.run("sleep 1.1; (exit 4)", 3);
    shell.run("(exit 5)", 4);
    let notes = shell.notes.lock().unwrap();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!((notes[0].title.as_str(), notes[0].failed), ("sleep 1.1", false));
    assert!(notes[0].body.starts_with("Done in 1.1"), "{}", notes[0].body);
    assert!(notes[1].failed && notes[1].body.starts_with("Failed with exit 4 after 1.1"), "{}", notes[1].body);
}

#[test]
fn ending_an_ssh_session_is_not_announced() {
    let shell = with_ssh("ssh-notes", "/bin/bash", "PS1='far% '");
    shell.run("ssh pi", 1);
    shell.run("sleep 1.1", 2);
    // The session has run longer than the threshold by now; the command inside counts, ssh does not.
    shell.run("exit", 3);
    let notes = shell.notes.lock().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].title, "sleep 1.1");
}
