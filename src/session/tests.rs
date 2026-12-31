//! Drives a real zsh through a real PTY.

use std::sync::Mutex;
use std::time::Duration;

use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Cell;

use super::*;
use crate::blocks::{block_at, copy_text, neighbour, output_text, range};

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
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: Some(home), run, greeting: None };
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

/// A state with no shell behind it, and what it would send to one.
fn bare_state() -> (State, std::sync::mpsc::Receiver<Out>) {
    let (writer, sent) = std::sync::mpsc::channel();
    let listener = Listener::new(writer, Arc::new(|_| {}));
    (State::new(SIZE, 100, listener, Vec::new()), sent)
}

fn line_tag(state: &State, column: usize) -> Option<u64> {
    crate::blocks::cell_tag(&state.term.grid()[Line(0)][alacritty_terminal::index::Column(column)])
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
fn copying_a_block_takes_the_command_and_its_output() {
    let shell = Shell::start("copy", "", "", &[]);
    shell.wait_prompt(0);
    shell.run(r"printf '\ue5fb src\n'", 1);
    shell.run("true", 2);
    let state = shell.session.state.lock();
    let copy = |id| copy_text(&state.term, state.blocks.get(id).unwrap()).unwrap();
    assert_eq!(copy(0), "printf '\\ue5fb src\\n'\nsrc");
    assert_eq!(copy(1), "true");
}

#[test]
fn stepping_through_blocks_reaches_every_command_and_ends_at_the_prompt() {
    let shell = Shell::start("step", "", "", &[]);
    shell.wait_prompt(0);
    // The second is taller than the screen, and Return alone makes a block without a command.
    shell.run("echo one", 1);
    shell.run("seq 1 40", 2);
    shell.run("", 3);
    shell.run("echo three", 4);
    let state = shell.session.state.lock();
    let step = |from, back| neighbour(&state.term, &state.blocks, from, back);
    assert_eq!([step(None, true), step(Some(3), true), step(Some(1), true), step(Some(0), true)], [Some(3), Some(1), Some(0), Some(0)]);
    assert_eq!([step(Some(0), false), step(Some(1), false), step(Some(3), false)], [Some(1), Some(3), None]);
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
        // Give zsh time to redraw its prompt, which must not disturb the blocks.
        std::thread::sleep(Duration::from_millis(150));
        shell.wait(&format!("blocks intact at {columns} columns"), |s| {
            let Some(r) = range(&s.term, 1) else { return false };
            output_text(&s.term, 0).as_deref() == Some(long.as_str())
                && output_text(&s.term, 1).as_deref() == Some(numbers.as_str())
                && block_at(&s.term, r.end) == Some(1)
                && block_at(&s.term, Line(r.start.0 - 1)) == Some(0)
        });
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
fn a_pasted_command_waits_on_the_prompt() {
    let shell = Shell::start("paste", "", "", &[]);
    shell.wait_prompt(0);
    shell.session.write("echo kept; ");
    // zsh turns it on just after the prompt.
    shell.wait("paste mode", |s| s.term.mode().contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE));
    let mode = *shell.session.state.lock().term.mode();
    shell.session.write(crate::keys::paste("echo one\necho two", mode));
    shell.wait("pasted text", |s| screen(s).contains("echo two"));
    // Typed text stays, the paste is not run, and the next line takes it all.
    assert!(screen(&shell.session.state.lock()).contains("echo kept; echo one"));
    assert!(shell.session.state.lock().blocks.at_prompt());
    shell.run("", 1);
    assert_eq!(output_text(&shell.session.state.lock().term, 0).unwrap(), "kept\none\ntwo");
}

#[test]
fn option_right_takes_one_word_of_the_suggestion() {
    let shell = Shell::start("words", "", "echo rsync -av host:b\nls /usr/local/bin\n", &[]);
    shell.wait_prompt(0);
    // Option+Right as Kubbur sends it. Each word is taken up to the next one.
    shell.session.write("echo rs");
    shell.wait("suggestion", |s| screen(s).contains("% echo rsync -av host:b"));
    shell.session.write("\x1bf");
    // Typed one at a time: the suggestion is drawn again between keys, not while more are waiting.
    std::thread::sleep(Duration::from_millis(300));
    shell.session.write("\x1bf");
    // The rest is still only a suggestion, so it is not run.
    shell.wait("second word", |s| screen(s).contains("% echo rsync -av host:b"));
    shell.run("", 1);
    assert_eq!(command(&shell, 0).0, "echo rsync -av ");
    // Without a suggestion it is the usual word movement.
    shell.session.write("x y\x01\x1bfZ");
    shell.run("", 2);
    assert_eq!(command(&shell, 1).0, "x Zy");
}

#[test]
fn a_word_of_the_suggestion_follows_your_wordchars() {
    let shell = Shell::start("wordchars", "WORDCHARS=", "ls /usr/local/bin\n", &[]);
    shell.wait_prompt(0);
    shell.session.write("ls /u");
    shell.wait("suggestion", |s| screen(s).contains("% ls /usr/local/bin"));
    shell.session.write("\x1bf");
    shell.run("", 1);
    assert_eq!(command(&shell, 0).0, "ls /usr/");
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

/// Our side of ssh, as the far end describes it.
fn far(shell: &str) -> String {
    format!("{}/{shell}", if cfg!(target_os = "macos") { "Darwin" } else { "Linux" })
}

/// A bash new enough for blocks. macOS comes with 3.2, so there the tests that need one are
/// skipped unless Homebrew's is installed; anywhere else it has to be there.
fn bash_path() -> Option<&'static str> {
    let new = |path: &&str| {
        let test = "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))";
        std::process::Command::new(path).args(["-c", test]).status().is_ok_and(|s| s.success())
    };
    let found = ["/bin/bash", "/opt/homebrew/bin/bash", "/usr/local/bin/bash"].into_iter().find(new);
    assert!(found.is_some() || cfg!(target_os = "macos"), "these tests need bash 4.4");
    if found.is_none() {
        eprintln!("skipped: no bash 4.4 here");
    }
    found
}

#[test]
fn ssh_sessions_have_blocks_with_bash() {
    let Some(bash) = bash_path() else { return };
    let shell = with_ssh("ssh-bash", bash, "PS1='far% '; greeting=hi; HISTCONTROL=ignoreboth");
    shell.run("ssh -p 22 pi", 1);
    shell.run("echo $greeting $0; false", 2);
    shell.run("echo $?", 3);
    // Neither of these gets a new history entry.
    shell.run("echo $?", 4);
    shell.run(" echo 'secret   100%'", 5);
    shell.run("ls -A", 6);
    {
        let state = shell.session.state.lock();
        assert_eq!(state.blocks.remote(), Some(far("bash").as_str()));
        assert_eq!(state.blocks.parent().unwrap().command.as_deref(), Some("ssh -p 22 pi"));
        assert!(state.blocks.parent().unwrap().is_running());
        // A new tab opens on this machine, so the far side's folder must not leak in.
        assert!(!state.cwd.as_ref().unwrap().ends_with("far"));
    }
    shell.run("exit 7", 7);

    assert_eq!(command(&shell, 1), ("echo $greeting $0; false".into(), Some(1), format!("hi {bash}")));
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
    assert_eq!(shell.session.state.lock().blocks.remote(), Some(far("zsh").as_str()));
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
    shell.run("command cat ~/calls", uses.len() as u64 + 1);
    let given: Vec<String> = uses.iter().map(|u| u.rsplit("| ").next().unwrap().split(' ').skip(1).count().to_string()).collect();
    assert_eq!(command(&shell, uses.len() as u64).2, given.join("\n"));
}

#[test]
fn launch_commands_continue_inside_ssh() {
    let Some(bash) = bash_path() else { return };
    let shell = with_ssh_and_launch("ssh-launch", bash, "PS1='far% '", &["ssh pi", "echo on ${PWD##*/}"]);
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
    assert_eq!((notes[0].title.as_str(), notes[0].failed), ("sleep", false));
    assert!(notes[0].body.starts_with("Done in 1.1"), "{}", notes[0].body);
    assert!(notes[1].failed && notes[1].body.starts_with("Failed with exit 4 after 1.1"), "{}", notes[1].body);
}

#[test]
fn ending_an_ssh_session_is_not_announced() {
    let Some(bash) = bash_path() else { return };
    let shell = with_ssh("ssh-notes", bash, "PS1='far% '");
    shell.run("ssh pi", 1);
    shell.run("sleep 1.1", 2);
    // The session has run longer than the threshold by now; the command inside counts, ssh does not.
    shell.run("exit", 3);
    let notes = shell.notes.lock().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].title, "sleep");
}

fn zsh_path() -> &'static str {
    if std::path::Path::new("/usr/bin/zsh").exists() { "/usr/bin/zsh" } else { "/bin/zsh" }
}

#[test]
fn your_shell_options_are_left_alone() {
    // Compare with a shell that Kubbur has nothing to do with, both while .zshrc
    // runs and at the prompt.
    let rc = "N=${N-kubbur}
        unsetopt > ~/rc.$N
        at_prompt() { unsetopt > ~/prompt.$N; [[ $N == kubbur ]] || exit }
        precmd_functions+=(at_prompt)";
    let shell = Shell::start("options", rc, "", &[]);
    shell.wait_prompt(0);
    shell.run("N=plain zsh -i", 1);
    shell.run("diff ~/rc.plain ~/rc.kubbur && diff ~/prompt.plain ~/prompt.kubbur && echo same", 2);
    assert_eq!(output_text(&shell.session.state.lock().term, 1).unwrap(), "same");
}

#[test]
fn exec_zsh_keeps_the_integration() {
    let rc = format!("export SHELL={}; alias rz='exec zsh -l'", zsh_path());
    let shell = Shell::start("exec", &rc, "", &[]);
    shell.wait_prompt(0);
    let absolute = format!("exec {} -i", zsh_path());
    let forms = ["exec zsh", "exec -l zsh", "exec -a myzsh zsh -l", "exec $SHELL", "exec \"$SHELL\" -l", "exec ${SHELL}", "rz", &absolute];
    for (i, form) in forms.iter().enumerate() {
        let id = 2 * i as u64;
        shell.session.write(format!("{form}\r"));
        shell.wait_prompt(id + 1);
        shell.run("echo still here", id + 2);
        let state = shell.session.state.lock();
        let block = state.blocks.get(id).unwrap();
        assert!(!block.is_running() && block.exit.is_none(), "{form}: {block:?}");
        assert_eq!(output_text(&state.term, id + 1).unwrap(), "still here", "{form}");
    }
    assert!(shell.notes.lock().unwrap().is_empty());
}

#[test]
fn a_failed_exec_is_undone_and_zdotdir_is_kept() {
    // The user's own ZDOTDIR must come back after we borrowed ZDOTDIR for an exec.
    let rc = "mkdir -p ~/zd; export ZDOTDIR=~/zd; echo \"PS1='%% '; MARK=zd\" > ~/zd/.zshrc; \
              omz() { print \"during:${KUBBUR_NAME-unset}:${KUBBUR_ZDOTDIR-unset}\" }";
    let shell = Shell::start("exec-undo", rc, "", &[]);
    shell.wait_prompt(0);
    shell.run("omz reload", 1);
    shell.run("echo after:${KUBBUR_NAME-unset}:${ZDOTDIR##*/}", 2);
    shell.run("exec zsh", 3);
    shell.run("echo $MARK ${ZDOTDIR##*/} ${KUBBUR_ZDOTDIR-unset}", 4);
    let state = shell.session.state.lock();
    let out = output_text(&state.term, 0).unwrap();
    assert!(out.starts_with("during:local:") && out.ends_with("/zd"), "{out}");
    assert_eq!(output_text(&state.term, 1).unwrap(), "after:unset:zd");
    // The new shell read the user's own .zshrc through our files, and cleaned up.
    assert_eq!(output_text(&state.term, 3).unwrap(), "zd zd unset");
}

#[test]
fn setup_survives_ksh_arrays() {
    let shell = Shell::start("ksh", "setopt ksh_arrays", "echo rsync -av host:b\n", &[]);
    shell.wait_prompt(0);
    shell.session.write("echo rs");
    shell.wait("suggestion", |s| screen(s).contains("% echo rsync -av host:b"));
    shell.session.write("\x15");
    shell.run("echo hello", 1);
    assert_eq!(command(&shell, 0).0, "echo hello");
    assert_eq!(output_text(&shell.session.state.lock().term, 0).unwrap(), "hello");
}

#[test]
fn setup_survives_err_exit() {
    let shell = Shell::start("errexit", "setopt err_exit err_return", "", &[]);
    shell.wait_prompt(0);
    shell.run("echo hello", 1);
    shell.run("echo again", 2);
    assert_eq!(output_text(&shell.session.state.lock().term, 1).unwrap(), "again");
}

#[test]
fn long_commands_are_cut_before_they_are_encoded() {
    let shell = Shell::start("long", "", "", &[]);
    shell.wait_prompt(0);
    // Encoded, every % is three characters, so a cut at 8000 would fall inside one.
    shell.run(&format!(": x{}", "%".repeat(8100)), 1);
    assert_eq!(command(&shell, 0).0.chars().count(), 8000);
}

#[test]
fn suggestions_are_not_looked_up_again_for_text_that_only_grew() {
    // Counts the history scans through a wrapper of the lookup function.
    let rc = "functions[_kubbur_real]=$functions[_kubbur_lookup]\n\
              _kubbur_lookup() { print x >> ~/lookups; _kubbur_real }";
    let shell = Shell::start("lookups", rc, "echo rsync -av host:b\nls\n", &[]);
    shell.wait_prompt(0);
    let lookups = || std::fs::read_to_string(shell_home("lookups").join("lookups")).unwrap_or_default().lines().count();
    let type_slowly = |text: &str| {
        for c in text.chars() {
            shell.session.write(c.to_string());
            std::thread::sleep(Duration::from_millis(60));
        }
    };
    // One scan at "ec", and "ech" and "echo" still start the same match.
    type_slowly("echo");
    shell.wait("suggestion", |s| screen(s).contains("% echo rsync -av host:b"));
    assert_eq!(lookups(), 1);
    // "qq" finds nothing; "qqq" cannot either.
    shell.session.write("\x15");
    type_slowly("qqqq");
    shell.wait("typed", |s| screen(s).contains("% qqqq"));
    assert_eq!(lookups(), 2);
    // Anything else is looked up again, and the next line starts fresh.
    type_slowly("\x7f");
    assert_eq!(lookups(), 3);
    shell.session.write("\x15");
    type_slowly("ls");
    shell.wait("typed", |s| screen(s).contains("% ls"));
    assert_eq!(lookups(), 4);
}

fn shell_home(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("kubbur-test-{}-{name}", std::process::id()))
}

#[test]
fn ssh_sessions_survive_strict_remote_profiles() {
    // Both options stay on in the interactive shell afterwards.
    let Some(bash) = bash_path() else { return };
    let shell = with_ssh("ssh-strict", bash, "set -eu; PS1='far% '; greeting=hi");
    shell.run("ssh pi", 1);
    shell.run("echo $greeting; true", 2);
    shell.run("echo ${PS0:-none}", 3);
    shell.run("exit", 4);
    assert_eq!(command(&shell, 1), ("echo $greeting; true".into(), Some(0), "hi".into()));
    assert_eq!(command(&shell, 2).2, "$(__kubbur_run >/dev/tty)");
}

#[test]
fn ssh_cleans_up_when_base64_does_not_work() {
    let shell = with_ssh("ssh-nob64", "/bin/bash", "PS1='far% '");
    let bin = shell_home("ssh-nob64").join("bin/base64");
    std::fs::write(&bin, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    shell.session.write("ssh pi\recho plain $((40 + 2)); ls -A; echo done$((1 + 1))\r");
    shell.wait("plain shell", |s| screen(s).contains("done2"));
    let state = shell.session.state.lock();
    let text = screen(&state);
    assert!(text.contains("plain 42") && !text.contains("kubbur."), "{text}");
}

#[test]
fn ssh_command_fits_in_dropbear() {
    let command = remote_command();
    assert!(command.len() < 8500, "{} bytes", command.len());
    assert_eq!(command.matches('\'').count(), 2);
}

#[test]
fn a_sync_that_never_ends_is_cut_off_under_constant_output() {
    let (mut state, _sent) = bare_state();
    let mut deadline = state.read(b"\x1b[?2026hframe", None);
    assert!(deadline.is_some());
    assert_eq!(screen(&state).trim_end(), "");
    // More output arrives without select() ever going idle; the deadline passes.
    deadline = state.read(b"more", Some(Instant::now() - Duration::from_millis(1)));
    assert_eq!(screen(&state).trim_end(), "framemore");
    assert!(deadline.is_none());
}

#[test]
fn marks_keep_their_place_among_text_held_by_a_sync() {
    let (mut state, _sent) = bare_state();
    // The prompt mark comes while "old" is still in the sync buffer.
    state.advance(b"\x1b[?2026hold\x1b]133;A;kubbur=local\x07new");
    assert_eq!(screen(&state).trim_end(), "oldnew");
    assert_eq!(line_tag(&state, 0), None);
    assert_eq!(line_tag(&state, 2), None);
    assert_eq!(line_tag(&state, 3), Some(0));
}

#[test]
fn programs_cannot_forge_block_tags() {
    let (mut state, _sent) = bare_state();
    state.advance(b"\x1b]8;;kubbur-block:7:0\x07a\x1b]8;;\x07\x1b]8;;\x01kubbur-block:7:0\x07b");
    assert_eq!(line_tag(&state, 0), None);
    assert_eq!(line_tag(&state, 1), None);
    state.advance(b"\x1b]133;A;kubbur=local\x07c");
    assert_eq!(line_tag(&state, 2), Some(0));
}

#[test]
fn queries_that_are_never_read_cannot_fill_memory() {
    let (mut state, sent) = bare_state();
    let query = "\x1b[5n".repeat(1000);
    for _ in 0..1000 {
        state.advance(query.as_bytes());
    }
    let queued: usize = sent
        .try_iter()
        .map(|out| match out {
            Out::Input(bytes) | Out::Reply(bytes) => bytes.len(),
        })
        .sum();
    assert!(queued < 1 << 20, "{queued} bytes of replies queued");
}

#[test]
fn a_shell_that_does_not_exist_is_replaced_and_named() {
    let mut config = Config::default();
    config.shell.integration = false;
    config.shell.program = "/nope/fish".into();
    let spawn = Spawn { size: SIZE, cell: (8, 16), dir: None, run: Vec::new(), greeting: None };
    let session = Session::spawn(&config, spawn, |_| {}).unwrap();
    assert!(screen(&session.state.lock()).contains("/nope/fish"));
}

#[test]
#[cfg(target_os = "macos")]
fn the_login_shell_starts_quietly_below_the_greeting() {
    let mut config = Config::default();
    config.shell.integration = false;
    // Not your own .zshrc and history: `login` sets HOME back, but leaves ZDOTDIR.
    let home = std::env::temp_dir().join(format!("kubbur-test-{}-login", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".zshrc"), "PS1='%% '\n").unwrap();
    let Some((program, args)) = login_shell() else { return };
    config.shell.program = "/usr/bin/env".into();
    config.shell.args = [format!("ZDOTDIR={}", home.display()), program].into_iter().chain(args).collect();
    let spawn = Spawn { size: SIZE, cell: (8, 16), dir: Some(home), run: Vec::new(), greeting: Some("halló\r\n".into()) };
    let shell = Shell { session: Session::spawn(&config, spawn, |_| {}).unwrap(), notes: Default::default() };
    shell.session.write("echo \"is $0\"\r");
    shell.wait("the shell", |s| screen(s).contains("\nis -"));
    let screen = screen(&shell.session.state.lock());
    assert!(screen.starts_with("halló\n") && !screen.contains("Last login") && screen.contains("% "), "{screen}");
}

#[test]
fn ls_draws_what_git_ignores_paler() {
    // An eza that says what it was given.
    let rc = r#"mkdir -p ~/bin; path=(~/bin $path)
print -r -- '#!/bin/sh
echo "args: $*"; [ -z "$EZA_CONFIG_DIR" ] || cat "$EZA_CONFIG_DIR/theme.yml"' > ~/bin/eza; chmod +x ~/bin/eza
alias ls='eza -a'; export GIT_CONFIG_GLOBAL=/dev/null
rm -rf ~/repo; mkdir -p ~/repo/out/deep ~/repo/src; cd ~/repo; git init -q
print -l out '*.log' > .gitignore; touch "it's.log" $'new
line.log' kept src/a.log"#;
    let shell = Shell::start("eza", rc, "", &[]);
    shell.wait_prompt(0);
    let run = |id: u64, line: &str| {
        shell.run(line, id + 1);
        output_text(&shell.session.state.lock().term, id).unwrap()
    };
    let here = run(0, "ls");
    assert!(here.starts_with("args: -a\nfilenames:\n") && here.contains("'it''s.log'") && here.contains("'out'"), "{here}");
    assert!(!here.contains("kept") && !here.contains("src") && !here.contains("line.log"), "{here}");
    // Where clear empties the scrollback too, its own block goes with it.
    shell.run("clear", 2);
    let other = run(2, "ls src");
    assert!(other.contains("args: -a src") && other.contains("'a.log'") && !other.contains("'out'"), "{other}");
    // Nothing ignored, everything ignored, not on the screen, a theme of your own.
    assert_eq!(run(3, "ls .git"), "args: -a .git");
    assert_eq!(run(4, "ls out"), "args: -a out");
    assert_eq!(run(5, "ls | cat"), "args: -a");
    run(6, "mkdir ~/own; echo mine > ~/own/theme.yml");
    assert_eq!(run(7, "EZA_CONFIG_DIR=~/own ls"), "args: -a\nmine");
}

#[test]
fn cat_numbers_the_lines_of_files_you_look_at() {
    // Only the system's folders, so no bat, until one that says what it was given is put there.
    let rc = r#"path=(/usr/bin /bin); mkdir -p ~/bin
print -r -- '#!/bin/sh
echo "$BAT_THEME $*"' > ~/bin/bat; chmod +x ~/bin/bat
print -l 'fn a() {' $'\tb' '' '  c' > "a b.rs"; print -rn 'no end' > -dash; print -n 'x\0y\n' > binary; : > empty
yes 0123456789 | head -c 2000000 > big
show() { cat "a b.rs" }"#;
    let shell = Shell::start("cat", rc, "", &[]);
    shell.wait_prompt(0);
    let numbers = |text: &str| text.chars().map(|c| crate::numbers::shown(c).unwrap_or(c)).collect::<String>();
    let run = |id: u64, line: &str| {
        shell.run(line, id + 1);
        numbers(&output_text(&shell.session.state.lock().term, id).unwrap())
    };
    let plain = "fn a() {\n\tb\n\n  c";
    let numbered = "1 fn a() {\n2         b\n3 \n4   c";
    assert_eq!(run(0, "cat 'a b.rs'"), numbered);
    let copied = {
        let state = shell.session.state.lock();
        copy_text(&state.term, state.blocks.get(0).unwrap()).unwrap()
    };
    assert_eq!(copied, format!("cat 'a b.rs'\n{plain}"));
    // Each file from 1, and what cat has to say of one that is not there.
    let two = run(1, "cat ./-dash empty nope 'a b.rs'");
    assert!(two.starts_with("1 no end\ncat: nope: ") && two.ends_with(numbered), "{two}");
    assert_eq!(command(&shell, 1).1, Some(1));
    // All that is not a look at a text file.
    for (id, line) in (2..).zip(["cat < 'a b.rs'", "cat 'a b.rs' | cat", "print -r -- \"$(cat 'a b.rs')\"", "show", "command cat 'a b.rs'"]) {
        assert_eq!(run(id, line), plain, "{line}");
    }
    assert!(run(7, "cat -n 'a b.rs'").contains("1\tfn a"));
    assert!(run(8, "cat binary").starts_with('x'));
    // So long that its own prompt is gone, and all that was numbered before it.
    shell.run("cat big", 10);
    assert!(!screen(&shell.session.state.lock()).contains(|c| crate::numbers::shown(c).is_some()));
    shell.run("clear; path=(~/bin $path)", 11);
    let bat = "--color=always --style=plain --paging=never --wrap=never --tabs=0 --";
    let bare = |id: u64, line: &str| {
        shell.run(line, id + 1);
        crate::blocks::without_icons(&output_text(&shell.session.state.lock().term, id).unwrap())
    };
    assert_eq!(bare(11, "cat 'a b.rs'"), format!("ansi {bat} a b.rs"));
    assert_eq!(bare(12, "BAT_THEME=mine cat empty"), format!("mine {bat} empty"));
}

#[test]
fn grep_diff_man_and_less_have_colours() {
    // A man and a less that say what they were given.
    let rc = r#"path=(/usr/bin /bin); mkdir -p ~/bin
print -r -- '#!/bin/sh
echo "$* ${LESS_TERMCAP_md:+coloured}"' > ~/bin/man
print -r -- '#!/bin/sh
echo "$LESS|$LESSOPEN|$*"' > ~/bin/less; chmod +x ~/bin/*
print -l one two > a; print -l one 2 > b; print x > "c d.log"; mkdir -p dir; unset LESS LESSOPEN
rm -f ~/bin/bat; path=(~/bin $path)"#;
    let shell = Shell::start("colours", rc, "", &[]);
    shell.wait_prompt(0);
    let run = |id: u64, line: &str| {
        shell.run(line, id + 1);
        output_text(&shell.session.state.lock().term, id).unwrap()
    };
    let coloured = |id: u64| {
        let state = shell.session.state.lock();
        let r = range(&state.term, id).unwrap();
        let row = |l| (0..SIZE.columns).any(|c| state.term.grid()[Line(l)][Column(c)].fg != Cell::default().fg);
        (r.output.0..=r.end.0).any(row)
    };
    assert_eq!(run(0, "grep w a"), "two");
    assert!(coloured(0));
    assert_eq!(run(1, "diff a b"), "2c2\n< two\n---\n> 2");
    assert!(coloured(1) && command(&shell, 1).1 == Some(1));
    // Nothing of that goes into a pipe.
    assert_eq!(run(2, "grep w a | cat -v; diff a b | cat -v"), "two\n2c2\n< two\n---\n> 2");
    assert_eq!(run(3, "man ls"), "ls coloured");
    assert_eq!(run(4, "less -N a"), "-FR||-N a");
    assert_eq!(run(5, "LESS=-X less a"), "-X||a");
    shell.run("clear; ln -s /usr/bin/true ~/bin/bat; rehash", 7);
    let bat = "|bat --color=always --style=plain --paging=never --wrap=never --tabs=0 -- %s|";
    assert_eq!(run(7, "less -N a b"), format!("-FR|{bat}-R -N a b"));
    for (id, given) in (8..).zip(["+F a", "a nope", "dir", "'c d.log'", "-N", "a | cat"]) {
        assert_eq!(run(id, &format!("less {given}")), format!("-FR||{}", given.replace('\'', "").replace(" | cat", "")));
    }
    assert_eq!(run(14, "LESSOPEN=mine less a"), "-FR|mine|a");
}

#[test]
fn update_installs_only_what_is_newer() {
    // A curl that knows the newest release from a file, and has an installer that only says so. A ps
    // that knows no Kubbur, as the tests may run in one, until ~/pid names what to take for it.
    let rc = r#"mkdir -p ~/bin; path=(~/bin $path)
print -r -- '#!/bin/sh
case "$*" in
  *releases/latest*) [ -s ~/newest ] && printf %s "https://github.com/x/releases/tag/v$(cat ~/newest)" ;;
  *) echo "echo installing" ;;
esac' > ~/bin/curl
print -r -- '#!/bin/sh
[ -s ~/pid ] || { echo 1; exit; }
case "$*" in
  *ppid=*) cat ~/pid ;;
  *) [ "$4" = "$(cat ~/pid)" ] && echo "/My Apps/Kubbur.app/Contents/MacOS/kubbur" || echo zsh ;;
esac' > ~/bin/ps
print -r -- '#!/bin/sh
echo "$*" > ~/opened' > ~/bin/open
chmod +x ~/bin/*; rm -f ~/pid ~/opened"#;
    let shell = Shell::start("update", rc, "", &[]);
    shell.wait_prompt(0);
    let have = env!("CARGO_PKG_VERSION");
    let newest = format!("Kubbur {have} is the newest.");
    let update = |id: u64, release: &str| {
        shell.run(&format!("print -rn '{release}' > ~/newest"), id + 1);
        shell.run("/update", id + 2);
        output_text(&shell.session.state.lock().term, id + 1).unwrap()
    };
    assert_eq!(update(0, have), newest);
    assert_eq!(update(2, "0.0.9"), newest);
    assert_eq!(update(4, "100.0.0"), format!("Kubbur {have} → 100.0.0\ninstalling"));
    assert_eq!(update(6, ""), "Kubbur: could not reach GitHub. Nothing was changed.");
    assert_eq!(command(&shell, 7).1, Some(1));

    // It offers to restart Kubbur, here a sleep, and opens it once it is gone.
    shell.run("print -rn 100.0.0 > ~/newest; sleep 60 &!; print $! > ~/pid", 9);
    let ask = |answer: &str| {
        shell.session.write("/update\r");
        shell.wait("the question", |s| screen(s).trim_end().ends_with("[y/N]"));
        shell.session.write(answer);
    };
    ask("n");
    shell.wait_prompt(10);
    shell.run("kill -0 $(<~/pid) && print still there", 11);
    assert_eq!(output_text(&shell.session.state.lock().term, 10).unwrap(), "still there");
    shell.run("clear", 12);
    ask("y");
    shell.wait_prompt(13);
    shell.run("until [[ -s ~/opened ]]; do sleep 0.05; done; print -r -- \"$(<~/opened)\"; kill -0 $(<~/pid) 2>/dev/null || print gone", 14);
    assert_eq!(output_text(&shell.session.state.lock().term, 13).unwrap(), "/My Apps/Kubbur.app\ngone");
}

#[test]
fn a_tab_is_on_the_machine_for_as_long_as_ssh_runs() {
    let shell = Shell::start("place", "ssh() { read x }", "", &[]);
    let place = || crate::tab::place(&shell.session.state.lock());
    shell.wait_prompt(0);
    assert!(place().0.is_none() && place().1.is_some());
    shell.session.write("ssh -p 22 me@pi\r");
    shell.wait("ssh", |s| s.blocks.last().is_some_and(|b| b.is_running()));
    assert_eq!(place().0.as_deref(), Some("pi"));
    shell.session.write("\r");
    shell.wait_prompt(1);
    assert_eq!(place().0, None);
}

#[test]
fn a_blank_line_from_the_prompt_is_not_left_on_top() {
    const PROMPT: &str = "\x1b]133;A;kubbur=local\x07% ";
    let row = |before: &str| {
        let (mut state, _sent) = bare_state();
        state.advance(format!("{before}{PROMPT}").as_bytes());
        state.term.grid().cursor.point.line.0
    };
    // A new window, and after `clear`.
    assert_eq!((row("\r\n"), row("abc\r\n\x1b[H\x1b[2J\r\n")), (0, 0));
    // Not what stands below something, or was asked for.
    assert_eq!((row(""), row("a\r\n"), row("a\r\n\r\n"), row("\r\n\r\n\r\n")), (0, 1, 2, 3));
    assert_eq!(row("\x1b[41m \x1b[0m\r\n"), 1);
}

#[test]
fn nor_is_one_that_comes_after_the_mark() {
    // In a new tab Kubbur's hook is still the first, and the prompt's own prints its line after it.
    let draw = |before: &str, blank: &str| {
        let (mut state, _sent) = bare_state();
        state.advance(format!("{before}\x1b]133;A;kubbur=local\x07{blank}~/dir\r\n> \x1b]133;B\x07").as_bytes());
        let cursor = state.term.grid().cursor.point;
        (screen(&state).trim_end().to_string(), cursor.line.0, cursor.column.0, state.term.history_size(), line_tag(&state, 0))
    };
    assert_eq!(draw("", "\r\n"), ("~/dir\n>".into(), 1, 2, 0, Some(0)));
    assert_eq!(draw("", ""), draw("", "\r\n"));
    // Below something it stays, and so do more of them.
    assert_eq!(draw("a\r\n", "\r\n").1, 3);
    assert_eq!(draw("", "\r\n\r\n").1, 3);
}

#[test]
fn a_password_prompt_is_noticed() {
    let shell = Shell::start("password", "", "", &[]);
    shell.wait_prompt(0);
    assert!(!shell.session.hides_typing(), "the line editor is not a password prompt");
    shell.session.write("sh -c 'stty -echo; printf Password:; read x; stty echo; echo; echo shown; read y'\r");
    shell.wait("the question", |s| screen(s).contains("\nPassword:"));
    assert!(shell.session.hides_typing());
    shell.session.write("secret\r");
    shell.wait("the answer", |s| screen(s).contains("\nshown"));
    assert!(!shell.session.hides_typing(), "an ordinary question is not one");
    shell.session.write("\r");
}

#[test]
fn events_the_window_has_no_time_for_cannot_fill_memory() {
    let (writer, _sent) = std::sync::mpsc::channel();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let sink = kept.clone();
    let listener = Listener::new(writer, Arc::new(move |notice| sink.lock().unwrap().push(notice)));
    let mut state = State::new(SIZE, 100, listener, Vec::new());
    for _ in 0..10_000 {
        state.advance(b"\x07\x1b]0;old\x07\x1b]7;file:///tmp\x07\x1b]7;file:///usr\x07\x1b]11;?\x07");
    }
    state.advance(b"\x1b]0;new\x07");
    assert_eq!(kept.lock().unwrap().len(), MAX_WAITING);
    assert_eq!(state.program_title().as_deref(), Some("new"));
    // Once the window has caught up they get through again.
    kept.lock().unwrap().clear();
    state.advance(b"\x07");
    assert_eq!(kept.lock().unwrap().len(), 1);
}

#[test]
fn answers_from_the_window_count_towards_the_same_cap() {
    let (writer, sent) = std::sync::mpsc::channel();
    let listener = Listener::new(writer, Arc::new(|_| {}));
    // What a tab answers to a colour query.
    for _ in 0..100_000 {
        listener.reply("\x1b]11;rgb:1515/1818/1c1c\x07".into());
    }
    let queued = sent.try_iter().count();
    assert!(queued > 0 && queued < 10_000, "{queued} replies queued");
}

// alacritty_terminal 0.26 leaves the second half of a wide character alone in column 0 after
// "delete character" there, then steps back from it with an unchecked subtraction: a panic,
// which aborts every tab.
#[test]
fn half_a_wide_character_in_column_0_cannot_crash_the_cursor() {
    let (mut state, _sent) = bare_state();
    state.advance("漢\x1b[1G\x1b[P".as_bytes());
    assert_eq!(state.term.renderable_content().cursor.point.column.0, 0);
}

#[test]
fn half_a_wide_character_in_column_0_cannot_crash_copying() {
    let (mut state, _sent) = bare_state();
    // All in one read, so the row is in the scrollback before anyone could look at the screen.
    let mut output = "\x1b]133;A;kubbur=local\x07$ \x1b]133;C\x07\r\n漢\x1b[1G\x1b[P\r\nout\r\n".to_string();
    output.push_str(&"more\r\n".repeat(30));
    state.advance(output.as_bytes());
    assert!(state.term.grid().history_size() > 0);
    // What copying and selecting do first.
    state.tidy_all();
    let text = blocks::output_text(&state.term, 0).unwrap();
    assert!(text.contains("more"));
    let mut selection = Selection::new(SelectionType::Semantic, Point::new(state.term.topmost_line(), Column(0)), Side::Left);
    selection.update(Point::new(Line(0), Column(3)), Side::Right);
    state.term.selection = Some(selection);
    assert!(state.term.selection_to_string().is_some());
}

// Deleting a line below the top of the screen scrolls only part of it, which adds nothing to
// the history, yet alacritty_terminal moves the view of a user who scrolled back along with it.
// The view then points past the history and drawing panics.
#[test]
fn scrolling_part_of_the_screen_cannot_leave_the_view_past_the_history() {
    let (mut state, _sent) = bare_state();
    state.advance("line\r\n".repeat(30).as_bytes());
    state.term.scroll_display(alacritty_terminal::grid::Scroll::Top);
    let history = state.term.grid().history_size();
    assert_eq!(state.term.grid().display_offset(), history);
    state.advance(b"\x1b[2;1H\x1b[3M");
    assert!(state.term.grid().display_offset() <= history);
    let offset = state.term.grid().display_offset() as i32;
    let _ = crate::blocks::row_tag(&state.term, Line(-offset));
}

// Cmd+K and the shell's own clear throw the scrollback away; a selection made in it must go
// with it, or copying it indexes lines that no longer exist.
#[test]
fn a_selection_in_cleared_history_is_dropped_with_it() {
    let (mut state, _sent) = bare_state();
    state.advance("line\r\n".repeat(40).as_bytes());
    let top = Point::new(state.term.topmost_line(), Column(0));
    let mut selection = Selection::new(SelectionType::Simple, top, Side::Left);
    selection.update(Point::new(Line(2), Column(3)), Side::Right);
    state.term.selection = Some(selection);
    assert!(state.term.selection_to_string().is_some());
    state.drop_history_on_clear();
    state.advance(b"x");
    assert_eq!(state.term.grid().history_size(), 0);
    assert_eq!(state.term.selection_to_string(), None);
}

fn threads_now() -> usize {
    if cfg!(target_os = "macos") {
        // One line per thread, below a heading.
        let out = std::process::Command::new("ps").args(["-M", &std::process::id().to_string()]).output().unwrap();
        return String::from_utf8_lossy(&out.stdout).lines().count() - 1;
    }
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

fn descriptors_now() -> usize {
    std::fs::read_dir("/dev/fd").unwrap().count()
}

// Opening and closing tabs over and over must not leave threads or descriptors behind.
#[test]
fn closed_sessions_leave_no_threads_or_descriptors() {
    const CHILD: &str = "KUBBUR_LEAK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // Counted in a process of its own: the other tests start sessions at the same time.
        let name = format!("{}::closed_sessions_leave_no_threads_or_descriptors", module_path!().trim_start_matches("kubbur::"));
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&name, "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("sessions: threads"), "{text}");
        println!("{}", text.lines().find(|l| l.contains("sessions: threads")).unwrap());
        return;
    }
    let mut config = Config::default();
    config.shell.integration = false;
    config.shell.program = "/bin/sh".into();
    let open_and_close = |wait: bool| {
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: None, run: Vec::new(), greeting: None };
        let session = Session::spawn(&config, spawn, |_| {}).unwrap();
        session.write("echo hi\r");
        let deadline = Instant::now() + Duration::from_secs(5);
        while wait && !screen(&session.state.lock()).contains("hi\n") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let threads = threads_now();
    for i in 0..5 {
        open_and_close(i % 2 == 0);
    }
    let settle = |threads: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while threads_now() > threads && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    settle(threads);
    let fds = descriptors_now();
    let n = std::env::var("KUBBUR_LEAK_SESSIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    for i in 0..n {
        open_and_close(i % 2 == 0);
    }
    settle(threads);
    let (threads_after, fds_after) = (threads_now(), descriptors_now());
    println!("{n} sessions: threads {threads} -> {threads_after}, descriptors {fds} -> {fds_after}");
    assert!(threads_after <= threads, "threads {threads} -> {threads_after}");
    assert!(fds_after <= fds, "descriptors {fds} -> {fds_after}");
}

// Closing a tab must end its shell also in the middle of output, which a Mac holds a program
// back for until it is read, and when the shell ignores the signal.
#[test]
fn closing_a_tab_ends_its_shell() {
    let within = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        done()
    };
    for script in ["exec yes ready", "trap '' HUP; echo ready; cat"] {
        let mut config = Config::default();
        config.shell.integration = false;
        config.shell.program = "/bin/sh".into();
        config.shell.args = vec!["-c".into(), script.into()];
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: None, run: Vec::new(), greeting: None };
        let session = Session::spawn(&config, spawn, |_| {}).unwrap();
        assert!(within(&|| screen(&session.state.lock()).contains("ready")));
        let shell = session.pty.as_ref().unwrap().child().id() as i32;
        drop(session);
        assert!(within(&|| unsafe { libc::kill(shell, 0) } != 0), "still there: {script}");
    }
}

// Copying text that ends on the oldest line of the scrollback, when a wide character did not
// fit at the end of that line, makes alacritty_terminal look at the line before it.
#[test]
fn copying_the_oldest_line_cannot_look_before_it() {
    let (writer, _sent) = std::sync::mpsc::channel();
    let listener = Listener::new(writer, Arc::new(|_| {}));
    let mut state = State::new(Size { columns: 4, rows: 3 }, 100, listener, Vec::new());
    state.advance("abc漢x".as_bytes());
    let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(0)), Side::Left);
    selection.update(Point::new(Line(0), Column(3)), Side::Right);
    state.term.selection = Some(selection);
    state.tidy_all();
    assert_eq!(state.term.selection_to_string().unwrap().trim_end(), "abc");
}

/// Where some text was last drawn: its first cell, plus `offset` columns. zsh leaves part of the
/// old drawing above the new one when the window gets narrower.
fn find(state: &State, text: &str, offset: usize) -> Point {
    let term = &state.term;
    for line in (term.topmost_line().0..=term.bottommost_line().0).rev() {
        let row: String = (0..term.columns()).map(|c| term.grid()[Line(line)][Column(c)].c).collect();
        if let Some(at) = row.find(text) {
            return Point::new(Line(line), Column(row[..at].chars().count() + offset));
        }
    }
    panic!("no {text:?} on the screen:\n{}", screen(state));
}

impl Shell {
    fn click(&self, text: &str, offset: usize) {
        let keys = {
            let state = self.session.state.lock();
            state.move_cursor(find(&state, text, offset))
        };
        self.session.write(keys.unwrap_or_else(|| panic!("a click on {text:?} does nothing")));
    }

    /// Types something and waits until this is what the screen shows.
    fn type_and_see(&self, text: &str, seen: &str) {
        self.session.write(text);
        self.wait(seen, |s| screen(s).contains(seen));
    }
}

#[test]
fn a_click_moves_the_cursor_in_what_is_typed() {
    let shell = Shell::start("click", "export LC_ALL=C.UTF-8", "", &[]);
    shell.wait_prompt(0);
    // Wide and accented characters are one character each, however many cells they take.
    shell.type_and_see("echo það 日本 one two", "one two");
    shell.click("one", 0);
    shell.type_and_see("A", "日本 Aone two");
    shell.click("það", 1);
    shell.type_and_see("B", "þBað");
    shell.click("two", 1);
    shell.type_and_see("C", "tCwo");
    // Right of the text is its end, on the prompt is its start.
    shell.click("tCwo", 20);
    shell.type_and_see("D", "tCwoD");
    shell.run("", 1);
    assert_eq!(command(&shell, 0).0, "echo þBað 日本 Aone tCwoD");
    // The line that ran is no longer being typed, and an empty one has nowhere to go.
    let state = shell.session.state.lock();
    assert_eq!(state.move_cursor(find(&state, "echo", 2)), None);
}

#[test]
fn a_click_past_the_end_does_not_take_the_suggestion() {
    let shell = Shell::start("click-ghost", "", "echo rsync -av host:b\n", &[]);
    shell.wait_prompt(0);
    shell.type_and_see("echo rs", "% echo rsync -av host:b");
    shell.click("host:b", 2);
    shell.type_and_see("X", "% echo rsX");
    shell.run("", 1);
    assert_eq!(command(&shell, 0).0, "echo rsX");
}

#[test]
fn a_click_works_across_wrapped_and_broken_lines() {
    let mut shell = Shell::start("click-lines", "RPROMPT=right", "", &[]);
    shell.wait("prompt 0", |s| s.blocks.at_prompt() && screen(s).contains("right"));
    let long = format!("echo {}middle{}end", "a".repeat(50), "b".repeat(70));
    shell.type_and_see(&long, "end");
    shell.click("bbbend", 3);
    shell.type_and_see("1", "b1end");
    shell.click("echo", 0);
    shell.type_and_see("2", "2echo");
    // Drawn again at another width, prompt and all.
    shell.session.resize(Size { columns: 41, rows: 12 }, (8, 16));
    std::thread::sleep(Duration::from_millis(300));
    shell.click("2echo", 2);
    shell.type_and_see("3", "2e3cho");
    shell.click("b1end", 1);
    shell.type_and_see("4", "b41end");
    shell.session.write("\x15");
    std::thread::sleep(Duration::from_millis(100));

    let mode = *shell.session.state.lock().term.mode();
    shell.session.write(crate::keys::paste("echo first\necho second\necho third", mode));
    shell.wait("the paste", |s| screen(s).contains("echo third"));
    shell.click("first", 0);
    shell.type_and_see("5", "5first");
    shell.click("third", 0);
    shell.type_and_see("6", "6third");
    shell.click("second", 25);
    shell.type_and_see("7", "second7");
    shell.session.write("\r");
    shell.wait("the command", |s| s.blocks.get(0).is_some_and(|b| b.command.is_some()));
    assert_eq!(command(&shell, 0).0, "echo 5first\necho second7\necho 6third");
}

#[test]
fn a_click_works_in_vi_mode_and_inside_ssh() {
    let shell = Shell::start("click-vi", "bindkey -v", "", &[]);
    shell.wait_prompt(0);
    shell.type_and_see("echo one two", "one two");
    shell.click("one", 0);
    shell.type_and_see("A", "Aone two");

    for remote in bash_path().into_iter().chain([zsh_path()]) {
        let name = format!("click-ssh-{}", remote.rsplit('/').next().unwrap());
        let shell = with_ssh(&name, remote, "PS1='far%% '");
        shell.run("ssh pi", 1);
        shell.type_and_see("echo one two", "one two");
        shell.click("one", 0);
        shell.type_and_see("A", "Aone two");
        shell.click("two", 1);
        shell.type_and_see("B", "Aone tBwo");
        shell.run("", 2);
        assert_eq!(command(&shell, 1).0, "echo Aone tBwo", "{remote}");
    }
}
