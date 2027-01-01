//! The command line, as far as it goes without a window.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A home folder of its own, removed in the end.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("kubbur-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".config/kubbur/launch")).unwrap();
        Self(dir)
    }

    fn launch(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(".config/kubbur/launch").join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        run(&self.0, args)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Without a display, so that one that tries to open a window ends at once on Linux.
fn run(home: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kubbur"));
    command.args(args).env("HOME", home).env_remove("XDG_CONFIG_HOME").env_remove("DISPLAY").current_dir(home);
    command.output().unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// It ends with 1 and says why, on one line or with the help below.
fn fails(home: &Home, args: &[&str], why: &str) {
    let out = home.run(args);
    assert_eq!((out.status.code(), text(&out.stdout)), (Some(1), ""), "{args:?}");
    let said = text(&out.stderr);
    assert!(said.starts_with("kubbur: ") && said.contains(why), "{args:?}: {said}");
}

#[test]
fn says_what_it_can_do_and_which_one_it_is() {
    let home = Home::new("help");
    let [help, short] = ["--help", "-h"].map(|arg| home.run(&[arg]));
    assert!(help.status.success() && help.stderr.is_empty() && help.stdout == short.stdout);
    for option in ["[DIR]", "--launch NAME", "--print-config", "--version"] {
        assert!(text(&help.stdout).contains(option), "{option}");
    }
    for arg in ["--version", "-V"] {
        let out = home.run(&[arg]);
        assert!(out.status.success() && text(&out.stdout).starts_with(concat!("kubbur ", env!("CARGO_PKG_VERSION"))), "{arg}");
    }
}

#[test]
fn prints_the_config_that_is_in_the_examples() {
    let home = Home::new("config");
    let out = home.run(&["--print-config"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), include_str!("../examples/config.toml"));
    // Asking does not make one.
    assert!(!home.0.join(".config/kubbur/config.toml").exists());
}

#[test]
fn mistakes_end_it_before_a_window_opens() {
    let home = Home::new("mistakes");
    std::fs::write(home.0.join("file"), "").unwrap();
    home.launch("broken.toml", "[[window]]\n[[window.tab]]\ndir = 3\n");
    home.launch("empty.toml", "[[window]]\n");
    home.launch("typo.toml", "[[window]]\n[[window.tab]]\nfolder = '/'\n");
    home.launch("notes.txt", "");
    fails(&home, &["--nope"], "unknown option --nope");
    fails(&home, &["-x"], "--launch NAME");
    fails(&home, &["/nope/folder"], "/nope/folder is not a folder");
    fails(&home, &["file"], "file is not a folder");
    fails(&home, &[""], "is not a folder");
    fails(&home, &["--launch"], "--launch needs a name");
    fails(&home, &["--launch", "nope"], "nope.toml");
    fails(&home, &["--launch", "notes"], "notes.toml");
    fails(&home, &["--launch", "broken"], "line 3: expected text in quotes");
    fails(&home, &["--launch", "empty"], "empty.toml has no tabs");
    fails(&home, &["--launch", "typo"], "have: title, dir, run");
    // The first mistake counts, also after something that is right.
    fails(&home, &[".", "--nope"], "--nope");
}

#[test]
#[cfg(target_os = "linux")]
fn without_a_display_it_says_so() {
    let home = Home::new("display");
    for args in [&[][..], &["."]] {
        fails(&home, args, "could not reach an X server");
    }
}
