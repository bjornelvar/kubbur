//! The integration among everything people have in their own shells.

use super::*;

/// As a paste, which can have more lines than one.
fn paste_and_run(shell: &Shell, text: &str, next: u64) {
    shell.wait("paste mode", |s| s.term.mode().contains(TermMode::BRACKETED_PASTE));
    let mode = shell.session.state.lock().term.mode();
    shell.session.write(crate::keys::paste(text, mode));
    shell.run("", next);
}

#[test]
fn commands_are_recorded_to_the_letter() {
    let rc = "export LC_ALL=C.UTF-8; alias hi='echo aliased'; setopt interactive_comments hist_ignore_space";
    let shell = Shell::start("letter", rc, "", &[]);
    shell.wait_prompt(0);
    let commands = [
        ("echo 50%25 %0a %", "50%25 %0a %"),
        (r"print -r 'a\b' \\ \'", r"a\b \ '"),
        ("echo \"; kubbur=local; cmdline_url=x\"", "; kubbur=local; cmdline_url=x"),
        ("echo 日本 þú é 🎉", "日本 þú é 🎉"),
        ("hi there", "aliased there"),
        (" echo   secret  ", "secret"),
        ("echo a # with a comment", "a"),
        ("echo one; echo two && echo three | cat", "one\ntwo\nthree"),
        ("for i in 1 2; do\n  echo \"$i\"\ndone", "1\n2"),
        ("cat <<END\nsome text\n\n  more\nEND", "some text\n\n  more"),
        ("echo 'two\nlines'", "two\nlines"),
        ("f() {\n  echo in $1\n}; f here", "in here"),
        ("echo one \\\n  two", "one two"),
    ];
    for (i, (command, _)) in commands.iter().enumerate() {
        paste_and_run(&shell, command, i as u64 + 1);
    }
    for (i, (command, output)) in commands.iter().enumerate() {
        assert_eq!(self::command(&shell, i as u64), (command.to_string(), Some(0), output.to_string()));
    }
}

#[test]
fn every_way_a_command_can_end() {
    let shell = Shell::start("ends", "setopt no_bg_nice", "", &[]);
    shell.wait_prompt(0);
    let ends = [
        ("true", 0),
        ("false", 1),
        ("(exit 255)", 255),
        ("sh -c 'exit 42'", 42),
        ("nosuchcommand", 127),
        ("/etc/passwd", 126),
        ("sh -c 'kill -TERM $$'", 143),
        ("cat /nope/file", 1),
        ("return 7", 7),
        ("false | true", 0),
        ("true &", 0),
    ];
    for (i, (command, exit)) in ends.iter().enumerate() {
        shell.run(command, i as u64 + 1);
        assert_eq!(self::command(&shell, i as u64).1, Some(*exit), "{command}");
    }
}

#[test]
fn ctrl_c_ends_a_line_or_a_command() {
    let shell = Shell::start("ctrl-c", "", "", &[]);
    shell.wait_prompt(0);
    // A line that was not run is not a command.
    shell.type_and_see("echo never", "% echo never");
    shell.session.write("\x03");
    shell.wait_prompt(1);
    assert_eq!(shell.session.state.lock().blocks.get(0).unwrap().command, None);
    // One that runs.
    shell.session.write("echo on; sleep 100\r");
    shell.wait("sleep", |s| screen(s).contains("\non"));
    shell.session.write("\x03");
    shell.wait_prompt(2);
    assert_eq!(command(&shell, 1).1, Some(130));
    // One that stops, and goes on.
    shell.session.write("sleep 0.3\r");
    shell.wait("sleep", |s| s.blocks.last().is_some_and(|b| b.is_running()));
    std::thread::sleep(Duration::from_millis(100));
    shell.session.write("\x1a");
    shell.wait_prompt(3);
    assert!(command(&shell, 2).1.unwrap() > 128);
    shell.run("fg", 4);
    assert_eq!(command(&shell, 3).1, Some(0));
}

#[test]
fn a_line_that_cannot_be_parsed_is_not_left_running() {
    let shell = Shell::start("syntax", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("echo )", 1);
    shell.run("echo fine", 2);
    let state = shell.session.state.lock();
    assert!(!state.blocks.get(0).unwrap().is_running());
    drop(state);
    assert_eq!(command(&shell, 1), ("echo fine".into(), Some(0), "fine".into()));
}

#[test]
fn folders_of_any_name_are_followed() {
    let shell = Shell::start("folders", "export LC_ALL=C.UTF-8; mkcd() { mkdir -p -- \"$1\"; cd -- \"$1\" }", "", &[]);
    shell.wait_prompt(0);
    let home = shell_home("folders").canonicalize().unwrap();
    let names = [
        ("with space", "'with space'"),
        ("50% %41 %", "'50% %41 %'"),
        ("það 日本", "'það 日本'"),
        ("-dash", "-dash"),
        ("semi;colon&amp", "'semi;colon&amp'"),
        ("new\nline", "$'new\\nline'"),
        ("bell\u{7}esc\u{1b}[31m", "$'bell\\aesc\\e[31m'"),
        ("\\back'quote\"", "$'\\\\back\\'quote\"'"),
    ];
    for (i, (name, quoted)) in names.iter().enumerate() {
        shell.run(&format!("cd ~; mkcd {quoted}"), i as u64 + 1);
        let cwd = shell.session.state.lock().cwd.clone().unwrap();
        assert_eq!(cwd.canonicalize().unwrap(), home.join(name), "{name:?}");
    }
}

// The integration has to work and stay silent, whatever options the shell has.
#[test]
fn it_works_with_any_options() {
    let options = [
        "no_unset", "sh_word_split", "glob_subst", "ksh_glob", "ksh_arrays", "no_clobber", "warn_create_global warn_nested_var", "err_exit", "err_return",
        "null_glob", "csh_null_glob", "no_nomatch", "extended_glob", "no_prompt_subst", "no_prompt_percent", "no_prompt_cr", "no_prompt_sp", "posix_builtins",
        "posix_identifiers", "posix_strings", "posix_aliases", "typeset_silent", "no_function_argzero", "no_bare_glob_qual", "rc_expand_param", "rc_quotes",
        "no_multi_func_def", "ignore_braces", "no_short_loops", "no_equals", "c_precedences", "octal_zeroes", "hist_subst_pattern", "no_bang_hist",
        "csh_junkie_quotes", "csh_junkie_loops", "csh_junkie_history", "local_options", "share_history", "hist_ignore_all_dups", "pipe_fail", "no_multios", "vi",
    ];
    // A few at a time: this starts a lot of shells.
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while let Some(option) = options.get(next.fetch_add(1, Ordering::Relaxed)) {
                    works_with(option);
                }
            });
        }
    });
}

fn works_with(option: &str) {
    let name = format!("option-{}", option.replace(' ', "-"));
    std::fs::create_dir_all(shell_home(&name)).unwrap();
    // Set before the integration is read, and again in the usual place.
    std::fs::write(shell_home(&name).join(".zshenv"), format!("setopt {option}\n")).unwrap();
    let percent = if option == "no_prompt_percent" { "PS1='% '" } else { "" };
    let shell = Shell::start(&name, &format!("setopt {option}\n{percent}"), "echo one two three\n", &[]);
    shell.wait_prompt(0);
    assert_eq!(screen(&shell.session.state.lock()).trim(), "%", "{option} prints something");
    shell.session.write("echo o");
    shell.wait(&format!("the suggestion with {option}"), |s| screen(s).contains("% echo one two three"));
    shell.session.write("\x1b[C");
    shell.run("", 1);
    assert_eq!(command(&shell, 0), ("echo one two three".into(), Some(0), "one two three".into()), "{option}");
    shell.run("echo x | cat", 2);
    assert_eq!(command(&shell, 1), ("echo x | cat".into(), Some(0), "x".into()), "{option}");
    // This would end a shell that has err_exit on, as it should.
    if option != "err_exit" {
        shell.run("(exit 3)", 3);
        assert_eq!(command(&shell, 2), ("(exit 3)".into(), Some(3), String::new()), "{option}");
    }
}

#[test]
fn functions_and_aliases_of_your_own_win() {
    let rc = "for n in cat diff man less grep ssh eza; do functions[$n]=\"echo my $n\"; done";
    let shell = Shell::start("own-functions", rc, "", &[]);
    shell.wait_prompt(0);
    for (i, name) in ["cat", "diff", "man", "less", "grep", "ssh", "eza"].iter().enumerate() {
        shell.run(&format!("{name} x"), i as u64 + 1);
        assert_eq!(command(&shell, i as u64).2, format!("my {name}"));
    }
    let shell = Shell::start("own-aliases", "alias cat='echo my cat' grep='echo my grep'", "", &[]);
    shell.wait_prompt(0);
    shell.run("cat x; grep y", 1);
    assert_eq!(command(&shell, 0).2, "my cat x\nmy grep y");
}

#[test]
fn hooks_and_widgets_of_your_own_still_run() {
    let rc = r#"precmd() { seen=$? }; preexec() { ran="$1" }
chpwd() { echo moved }
zle-line-init() { inits=$((${inits:-0} + 1)) }; zle -N zle-line-init
my-widget() { BUFFER="echo from widget"; CURSOR=$#BUFFER }; zle -N my-widget; bindkey '^T' my-widget"#;
    let shell = Shell::start("hooks", rc, "", &[]);
    shell.wait_prompt(0);
    shell.run("(exit 9)", 1);
    shell.run("echo $seen $ran", 2);
    assert_eq!(command(&shell, 1).2, "9 echo $seen $ran");
    shell.run("cd /", 3);
    assert_eq!(command(&shell, 2).2, "moved");
    shell.type_and_see("\x14", "% echo from widget");
    shell.run("", 4);
    assert_eq!(command(&shell, 3), ("echo from widget".into(), Some(0), "from widget".into()));
    shell.run("echo $((inits > 3))", 5);
    assert_eq!(command(&shell, 4).2, "1");
}

#[test]
fn nothing_of_ours_is_in_the_environment_of_programs() {
    let shell = Shell::start("environment", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("env | grep -ci -e kubbur_ -e ^zdotdir", 1);
    assert_eq!(command(&shell, 0).2, "0");
    shell.run("echo $TERM $COLORTERM $TERM_PROGRAM $TERM_PROGRAM_VERSION", 2);
    assert_eq!(command(&shell, 1).2, format!("xterm-256color truecolor kubbur {}", crate::VERSION));
    // A shell in this one starts as usual, and ends like any command.
    shell.session.write("zsh -f\r");
    shell.wait("the inner shell", |s| screen(s).trim_end().ends_with('%') && !s.blocks.at_prompt());
    shell.session.write("echo inner $SHLVL; exit 4\r");
    shell.wait_prompt(3);
    let (_, exit, output) = command(&shell, 2);
    assert!(exit == Some(4) && output.contains("inner"), "{exit:?} {output}");
}

#[test]
fn suggestions_can_be_turned_off() {
    let shell = Shell::start_with("no-suggestions", "", "echo rsync\n", &[], |config| config.shell.suggestions = false);
    shell.wait_prompt(0);
    shell.type_and_see("echo r", "% echo r");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!screen(&shell.session.state.lock()).contains("rsync"));
    // Right is what it always was.
    shell.session.write("\x1b[D\x1b[CX");
    shell.run("", 1);
    assert_eq!(command(&shell, 0).0, "echo rX");
}

#[test]
fn without_the_integration_it_is_a_plain_shell() {
    let shell = Shell::start_with("plain", "", "echo rsync\n", &["echo queued"], |config| config.shell.integration = false);
    shell.wait("the prompt", |s| screen(s).contains('%'));
    shell.session.write("echo $((6 * 7)) ${ZDOTDIR-none} ${+functions[_kubbur_precmd]}\r");
    shell.wait("the output", |s| screen(s).contains("\n42 none 0\n"));
    let state = shell.session.state.lock();
    assert!(state.blocks.last().is_none() && state.cwd.is_none());
    assert!(!screen(&state).contains("queued"));
}

#[test]
fn suggestions_are_the_newest_that_start_the_same() {
    let history = "echo old one\necho [a-z]* \\x 'q'\necho new one\nls -la\necho 日本 þ\n";
    let shell = Shell::start("newest", "export LC_ALL=C.UTF-8", history, &[]);
    shell.wait_prompt(0);
    let mut next = 0;
    let mut accepts = |typed: &str, keys: &str, want: &str| {
        shell.type_and_see(typed, &format!("% {want}"));
        shell.session.write(keys);
        next += 1;
        shell.run("", next);
        assert_eq!(command(&shell, next - 1).0, want, "{typed:?} {keys:?}");
    };
    // By Right, End and Ctrl+E. What was just run is the newest from then on.
    accepts("echo n", "\x1b[C", "echo new one");
    accepts("echo o", "\x05", "echo old one");
    accepts("echo [", "\x1b[C", "echo [a-z]* \\x 'q'");
    accepts("echo 日", "\x1b[C", "echo 日本 þ");
    accepts("ls ", "\x1b[C", "ls -la");
}

#[test]
fn a_suggestion_goes_when_the_line_no_longer_fits_it() {
    let shell = Shell::start("ghosts", "", "echo rsync --all\n", &[]);
    shell.wait_prompt(0);
    let ghost = |on: bool| shell.wait(if on { "the suggestion" } else { "no suggestion" }, |s| screen(s).contains("--all") == on);
    shell.session.write("echo r");
    ghost(true);
    // Another letter, back again, the cursor inside the line, and the line gone.
    shell.session.write("x");
    ghost(false);
    shell.session.write("\x7f");
    ghost(true);
    shell.session.write("\x1b[D");
    ghost(false);
    shell.session.write("\x05");
    ghost(true);
    shell.session.write("\x15");
    ghost(false);
    // One letter is too little to go by.
    shell.session.write("e");
    std::thread::sleep(Duration::from_millis(200));
    ghost(false);
}

#[test]
fn programs_are_told_the_size_of_the_window() {
    let mut shell = Shell::start("size", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("stty size; echo $COLUMNS $LINES", 1);
    assert_eq!(command(&shell, 0).2, "12 60\n60 12");
    shell.session.resize(Size { columns: 71, rows: 23 }, (8, 16));
    std::thread::sleep(Duration::from_millis(200));
    shell.run("stty size; echo $COLUMNS $LINES", 2);
    assert_eq!(command(&shell, 1).2, "23 71\n71 23");
    // And while one runs.
    shell.session.write("(trap 'stty size; exit' WINCH; echo waiting; while :; do sleep 0.05; done)\r");
    shell.wait("waiting", |s| screen(s).contains("\nwaiting"));
    shell.session.resize(Size { columns: 50, rows: 20 }, (8, 16));
    shell.wait_prompt(3);
    assert!(command(&shell, 2).2.ends_with("20 50"));
}

#[test]
fn zsh_survives_the_smallest_window() {
    // It is up to zsh, which ends with an error when a line longer than the screen is edited in
    // one of 6 columns or fewer.
    const KEYS: &[&str] = &["printf '\\e[5;10r\\e[3S'\r", "echo j q j\r", "printf 'no line feed'\r", "cat ~/.zshrc", "\x1b[A", "\x1b[A", "\x0c", "\x01", "\x05", "\x15", "\t", "\x1b[D", "\x03", "q"];
    let mut shell = Shell::start("smallest", "", "", &[]);
    shell.wait_prompt(0);
    let mut rng = crate::session::fuzz::Rng(1);
    let smallest = Size { columns: crate::tab::MIN_COLUMNS, rows: crate::tab::MIN_ROWS };
    for _ in 0..8 {
        shell.session.resize(smallest, (8, 16));
        for _ in 0..40 {
            shell.session.write(*rng.pick(KEYS));
            std::thread::sleep(Duration::from_millis(10));
        }
        shell.session.resize(SIZE, (8, 16));
        std::thread::sleep(Duration::from_millis(50));
    }
    shell.session.write("\x03\x15echo still $((40 + 2))\r");
    shell.wait("zsh", |s| screen(s).contains("still 42"));
}

#[test]
fn a_flood_of_output_leaves_the_end_and_the_blocks() {
    let shell = Shell::start_with("flood", "", "", &[], |config| config.scrollback = 500);
    shell.wait_prompt(0);
    shell.run("echo before", 1);
    shell.run("seq 1 200000", 2);
    shell.run("echo after", 3);
    assert_eq!(command(&shell, 2).2, "after");
    let state = shell.session.state.lock();
    assert_eq!(state.blocks.get(1).unwrap().exit, Some(0));
    // The first ones are gone from the history, text and all.
    assert_eq!((range(&state.term, 0), output_text(&state.term, 0), block_at(&state.term, state.term.topmost_line())), (None, None, None));
    assert_eq!(state.term.grid().history_size(), 500);
    assert!(screen(&state).contains("\n200000\n"));
}

#[test]
fn clearing_the_screen_leaves_a_shell_that_works() {
    let shell = Shell::start("clear", "", "", &[]);
    shell.wait_prompt(0);
    shell.run("seq 1 30", 1);
    // Ctrl+L keeps the prompt's block, `clear` starts another.
    shell.session.write("\x0c");
    shell.wait("a clear screen", |s| s.term.grid()[Line(1)].is_empty() && !s.term.grid()[Line(0)].is_empty());
    assert_eq!(shell.session.state.lock().blocks.last().unwrap().id, 1);
    shell.run("echo x", 2);
    assert_eq!(command(&shell, 1), ("echo x".into(), Some(0), "x".into()));
    shell.run("clear", 3);
    shell.run("echo y", 4);
    assert_eq!(command(&shell, 3), ("echo y".into(), Some(0), "y".into()));
}

#[test]
fn the_end_of_the_shell_is_told() {
    let mut config = Config::default();
    config.shell.integration = false;
    config.shell.program = "/bin/sh".into();
    for (script, seen) in [("echo bye", "bye"), ("printf 'no line feed'; exit 3", "no line feed"), ("kill -9 $$", "")] {
        config.shell.args = vec!["-c".into(), script.into()];
        let spawn = Spawn { size: SIZE, cell: (8, 16), dir: None, run: Vec::new(), greeting: None };
        let (tell, told) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let session = Session::spawn(&config, spawn, move |notice| {
            if matches!(notice, Notice::Exited) {
                let _ = tell.lock().unwrap().send(());
            }
        }).unwrap();
        told.recv_timeout(Duration::from_secs(10)).expect("no word of the end");
        // All it printed has been read by then.
        assert_eq!(screen(&session.state.lock()).trim_end(), seen);
    }
}

#[test]
fn bash_far_away_keeps_what_its_profile_set_up() {
    let Some(bash) = bash_path() else { return };
    let profile = "PS1='far% '; PS0='[run]'; PROMPT_COMMAND='last=$?'; HISTTIMEFORMAT='%F '; alias hi='echo hi'; trap 'true' DEBUG";
    let shell = with_ssh("ssh-profile", bash, profile);
    shell.run("ssh pi", 1);
    shell.run("(exit 5)", 2);
    shell.run("echo $last $?", 3);
    shell.run("echo 50%25 'a  b' þ", 4);
    shell.run("hi", 5);
    assert_eq!(command(&shell, 1), ("(exit 5)".into(), Some(5), "[run]".into()));
    assert_eq!(command(&shell, 2), ("echo $last $?".into(), Some(0), "[run]5 5".into()));
    assert_eq!(command(&shell, 3).0, "echo 50%25 'a  b' þ");
    assert_eq!(command(&shell, 4).2, "[run]hi");
    shell.run("exit", 6);
}

#[test]
fn bash_far_away_has_blocks_for_what_goes_wrong() {
    let Some(bash) = bash_path() else { return };
    let shell = with_ssh("ssh-wrong", bash, "PS1='far% '");
    shell.run("ssh pi", 1);
    shell.type_and_see("echo never", "% echo never");
    shell.session.write("\x03");
    shell.wait_prompt(2);
    shell.session.write("echo on; sleep 100\r");
    shell.wait("sleep", |s| screen(s).contains("\non"));
    shell.session.write("\x03");
    shell.wait_prompt(3);
    assert_eq!(command(&shell, 2).1, Some(130));
    shell.run("echo fine", 4);
    assert_eq!(command(&shell, 3), ("echo fine".into(), Some(0), "fine".into()));
    shell.run("exit", 5);
    let state = shell.session.state.lock();
    assert!((0..5).all(|id| !state.blocks.get(id).unwrap().is_running()));
}

#[test]
fn an_empty_line_and_a_cleared_one_make_no_command() {
    let shell = Shell::start("empties", "", "", &[]);
    shell.wait_prompt(0);
    for id in 1..4 {
        shell.run("", id);
    }
    shell.session.write("echo x\x15");
    shell.run("", 4);
    shell.run("   ", 5);
    let state = shell.session.state.lock();
    assert!((0..5).all(|id| state.blocks.get(id).unwrap().command.as_deref().is_none_or(|c| c.trim().is_empty())));
    assert_eq!(neighbour(&state.term, &state.blocks, None, true).map(|id| state.blocks.get(id).unwrap().command.clone()).unwrap_or_default(), None);
}
