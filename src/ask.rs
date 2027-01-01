//! "How do I…" lookups: one question in, one command out.
//!
//! Kubbur has no network code or API keys. It runs whatever `ask.command` is set
//! to and never executes the answer; it only puts it on the prompt.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);
/// No answer is anywhere near this long; a tool printing more is stopped.
const MAX_OUTPUT: usize = 1 << 20;

/// Dropping it ends the question: the tool's process group is killed.
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// `remote` is "Linux/bash" or similar when the prompt is on another machine.
fn prompt(question: &str, remote: Option<&str>) -> String {
    let local = if cfg!(target_os = "macos") { "Darwin/zsh" } else { "Linux/zsh" };
    let (os, shell) = remote.unwrap_or(local).split_once('/').unwrap_or(("Unix", "sh"));
    let os = if os == "Darwin" { "macOS (BSD userland)" } else { os };
    format!(
        "Answer with one shell command for {shell} on {os}. Output only the command on a single line: \
         no explanation, no markdown, no alternatives. Where a detail is missing use an obvious \
         UPPERCASE placeholder such as FILE or USER@HOST.\n\nQuestion: {question}\n"
    )
}

/// Apps started from Finder get a bare PATH, so ask the login shell for the real one.
fn login_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        const MARK: &str = "__KUBBUR_PATH__";
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let mut cmd = Command::new(shell);
        cmd.args(["-lic", &format!("printf '\\n{MARK}%s\\n' \"$PATH\"")]);
        run(cmd, "", Duration::from_secs(10), &AtomicBool::new(false))
            .ok()
            .and_then(|out| out.lines().find_map(|l| l.strip_prefix(MARK).map(String::from)))
            .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
    })
}

fn run(mut cmd: Command, input: &str, timeout: Duration, cancel: &AtomicBool) -> Result<String, String> {
    // Own session: an interactive shell must not touch a terminal we were started from.
    unsafe {
        cmd.pre_exec(crate::sys::new_session);
    }
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{name} not found (see ask.command in config.toml)"),
            _ => format!("{name}: {e}"),
        })?;

    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_string();
    std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    // Set by a reader that hit the cap, so the loop below stops the tool.
    let overflow = Arc::new(AtomicBool::new(false));
    let collect = |pipe: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let overflow = overflow.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf);
            if buf.len() > MAX_OUTPUT {
                overflow.store(true, Ordering::Relaxed);
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    };
    let stdout = collect(Box::new(child.stdout.take().unwrap()));
    let stderr = collect(Box::new(child.stderr.take().unwrap()));
    // Negative pid: the whole process group, which setsid made ours.
    let stop = |child: &mut std::process::Child| {
        crate::sys::kill(-(child.id() as i32), crate::sys::SIGKILL);
        let _ = child.wait();
    };

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if cancel.load(Ordering::Relaxed) => {
                stop(&mut child);
                return Err("cancelled".into());
            },
            None if overflow.load(Ordering::Relaxed) => {
                stop(&mut child);
                return Err(format!("{name} printed more than {} KiB", MAX_OUTPUT >> 10));
            },
            None if Instant::now() > deadline => {
                stop(&mut child);
                return Err(format!("{name} did not answer within {}s", timeout.as_secs()));
            },
            None => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    if overflow.load(Ordering::Relaxed) {
        return Err(format!("{name} printed more than {} KiB", MAX_OUTPUT >> 10));
    }
    // A background grandchild can keep the pipe open; don't wait on it forever.
    let out = stdout.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    if status.success() {
        return Ok(out);
    }
    let err = stderr.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    let reason = err.lines().chain(out.lines()).map(str::trim).find(|l| !l.is_empty());
    Err(format!("{name}: {}", reason.unwrap_or("failed without a message")))
}

/// The reply without terminal escape sequences (colours, titles), whole, not just the ESC byte.
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                skip_csi(&mut chars);
            },
            '\x1b' if chars.peek() == Some(&']') => {
                chars.next();
                skip_osc(&mut chars);
            },
            // Two-character sequences such as ESC c. Another ESC starts over.
            '\x1b' => {
                chars.next_if(|c| (' '..='~').contains(c));
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{9d}' => skip_osc(&mut chars),
            c => out.push(c),
        }
    }
    out
}

fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while chars.next_if(|c| ('\x20'..='\x3f').contains(c)).is_some() {}
    chars.next_if(|c| ('\x40'..='\x7e').contains(c));
}

fn skip_osc(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while let Some(c) = chars.next_if(|c| *c != '\x1b') {
        if c == '\x07' || c == '\u{9c}' {
            return;
        }
    }
    // ESC \ ends it; any other ESC cuts it short.
    if chars.next_if_eq(&'\x1b').is_some() {
        chars.next_if_eq(&'\\');
    }
}

/// Reduce a reply to one line that cannot run itself when inserted.
pub fn clean(reply: &str) -> Option<String> {
    let reply = strip_escapes(reply);
    let mut command = String::new();
    for line in reply.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("```")) {
        match line.strip_suffix('\\') {
            Some(part) => {
                command.push_str(part.trim_end());
                command.push(' ');
            },
            None => {
                command.push_str(line);
                break;
            },
        }
    }
    let mut command: String = command.trim().chars().filter(|c| !c.is_control()).collect();
    if command.len() > 2 && command.starts_with('`') && command.ends_with('`') {
        command = command[1..command.len() - 1].to_string();
    }
    (!command.is_empty()).then_some(command)
}

pub fn ask(argv: &[String], question: &str, remote: Option<&str>, cancel: &AtomicBool) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or("ask.command is empty in config.toml")?;
    let path = login_path();
    // Resolve against that PATH ourselves; spawn would search the parent's.
    let resolved = if program.contains('/') {
        crate::config::expand_home(program)
    } else {
        std::env::split_paths(path)
            .map(|dir| dir.join(program))
            .find(|p| p.is_file())
            .ok_or_else(|| format!("{program} not found (see ask.command in config.toml)"))?
    };
    let mut cmd = Command::new(resolved);
    // A neutral directory keeps project files out of the tool's context.
    cmd.args(args).env("PATH", path).current_dir(std::env::temp_dir());
    clean(&run(cmd, &prompt(question, remote), TIMEOUT, cancel)?).ok_or_else(|| "got an empty answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn replies_become_one_safe_line() {
        assert_eq!(clean("head -n 7 FILE\n").as_deref(), Some("head -n 7 FILE"));
        assert_eq!(clean("```zsh\nls -la\n```").as_deref(), Some("ls -la"));
        assert_eq!(clean("`ls`").as_deref(), Some("ls"));
        assert_eq!(clean("rsync -a \\\n  SRC \\\n  DST\nexplanation").as_deref(), Some("rsync -a SRC DST"));
        assert_eq!(clean("ls\u{1b}[201~\r").as_deref(), Some("ls"));
        assert_eq!(clean("\u{1b}[1;32mls\u{1b}[0m -la\u{1b}]0;x\u{7}\u{1b}]8;;u\u{1b}\\ \u{9b}31m").as_deref(), Some("ls -la"));
        assert_eq!(clean("a\u{1b}\u{1b}[201~b\u{1b}[20\u{1b}[1~c\u{1b}").as_deref(), Some("abc"));
        assert_eq!(clean("\n ``` \n"), None);
    }

    #[test]
    fn asks_about_the_machine_the_prompt_is_on() {
        assert!(prompt("x", Some("Linux/bash")).contains("for bash on Linux."));
        assert!(prompt("x", Some("Darwin/zsh")).contains("for zsh on macOS (BSD userland)."));
    }

    #[test]
    fn runs_the_configured_command() {
        let argv = ["sh", "-c", "grep Question: | sed 's/Question: //'"].map(String::from);
        assert_eq!(ask(&argv, "echo hi", None, &never()).unwrap(), "echo hi");
        let argv = ["sh", "-c", "echo 'not logged in' >&2; exit 1"].map(String::from);
        assert_eq!(ask(&argv, "x", None, &never()).unwrap_err().split_once(": ").unwrap().1, "not logged in");
        assert!(ask(&["nope-nope".into()], "x", None, &never()).unwrap_err().contains("not found"));
    }

    #[test]
    fn a_tool_that_floods_is_stopped_at_once() {
        let argv = ["sh", "-c", "yes"].map(String::from);
        let start = Instant::now();
        assert!(ask(&argv, "x", None, &never()).unwrap_err().contains("more than"));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn dropping_the_cancel_ends_the_tool() {
        let cancel = Cancel::new();
        let flag = cancel.flag();
        let argv = ["sh", "-c", "sleep 4242"].map(String::from);
        let asking = std::thread::spawn(move || ask(&argv, "x", None, &flag));
        std::thread::sleep(Duration::from_millis(200));
        drop(cancel);
        assert_eq!(asking.join().unwrap().unwrap_err(), "cancelled");
        let out = Command::new("pgrep").args(["-f", "^sleep 4242"]).output().unwrap();
        assert!(out.stdout.is_empty(), "tool still running");
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_tool_that_hangs_is_stopped() {
        let start = Instant::now();
        let error = run(shell("echo half; sleep 4343"), "", Duration::from_millis(300), &never()).unwrap_err();
        assert!(error.contains("did not answer") && start.elapsed() < Duration::from_secs(5), "{error}");
        let left = Command::new("pgrep").args(["-f", "^sleep 4343"]).output().unwrap();
        assert!(left.stdout.is_empty(), "still running");
    }

    #[test]
    fn what_went_wrong_is_the_first_thing_it_said() {
        for (script, reason) in [
            ("echo; echo '  no key '; echo more; exit 1", "/bin/sh: no key"),
            ("echo out; echo err >&2; exit 2", "/bin/sh: err"),
            ("exit 3", "/bin/sh: failed without a message"),
            ("kill -9 $$", "/bin/sh: failed without a message"),
        ] {
            assert_eq!(run(shell(script), "", TIMEOUT, &never()), Err(reason.into()), "{script}");
        }
        assert!(run(Command::new("/nope/tool"), "", TIMEOUT, &never()).unwrap_err().contains("not found"));
        assert!(ask(&[], "x", None, &never()).unwrap_err().contains("empty"));
        assert_eq!(ask(&["true".into()], "x", None, &never()), Err("got an empty answer".into()));
    }

    #[test]
    fn a_tool_that_does_not_read_or_leaves_something_behind_still_answers() {
        // More of a question than a pipe holds.
        let long = "x".repeat(1 << 20);
        assert_eq!(run(shell("echo fine"), &long, TIMEOUT, &never()).as_deref(), Ok("fine\n"));
        assert_eq!(run(shell("wc -c"), &long, TIMEOUT, &never()).map(|out| out.trim().to_string()).as_deref(), Ok("1048576"));
        // Something in the background keeps its output open.
        let start = Instant::now();
        assert!(run(shell("sleep 5 & echo fine"), "", TIMEOUT, &never()).is_ok());
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
