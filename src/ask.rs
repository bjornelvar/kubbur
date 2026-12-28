//! "How do I…" lookups: one question in, one command out.
//!
//! Kubbur has no network code or API keys. It runs whatever `ask.command` is set
//! to and never executes the answer; it only puts it on the prompt.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);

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
        run(cmd, "", Duration::from_secs(10))
            .ok()
            .and_then(|out| out.lines().find_map(|l| l.strip_prefix(MARK).map(String::from)))
            .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
    })
}

fn run(mut cmd: Command, input: &str, timeout: Duration) -> Result<String, String> {
    // Own session: an interactive shell must not touch a terminal we were started from.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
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
    let collect = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    };
    let stdout = collect(Box::new(child.stdout.take().unwrap()));
    let stderr = collect(Box::new(child.stderr.take().unwrap()));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() > deadline => {
                // Negative pid: the whole process group, which setsid made ours.
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.wait();
                return Err(format!("{name} did not answer within {}s", timeout.as_secs()));
            },
            None => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    // A background grandchild can keep the pipe open; don't wait on it forever.
    let out = stdout.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    if status.success() {
        return Ok(out);
    }
    let err = stderr.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    let reason = err.lines().chain(out.lines()).map(str::trim).find(|l| !l.is_empty());
    Err(format!("{name}: {}", reason.unwrap_or("failed without a message")))
}

/// Reduce a reply to one line that cannot run itself when inserted.
pub fn clean(reply: &str) -> Option<String> {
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

pub fn ask(argv: &[String], question: &str, remote: Option<&str>) -> Result<String, String> {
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
    clean(&run(cmd, &prompt(question, remote), TIMEOUT)?).ok_or_else(|| "got an empty answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_become_one_safe_line() {
        assert_eq!(clean("head -n 7 FILE\n").as_deref(), Some("head -n 7 FILE"));
        assert_eq!(clean("```zsh\nls -la\n```").as_deref(), Some("ls -la"));
        assert_eq!(clean("`ls`").as_deref(), Some("ls"));
        assert_eq!(clean("rsync -a \\\n  SRC \\\n  DST\nexplanation").as_deref(), Some("rsync -a SRC DST"));
        assert_eq!(clean("ls\u{1b}[201~\r").as_deref(), Some("ls[201~"));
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
        assert_eq!(ask(&argv, "echo hi", None).unwrap(), "echo hi");
        let argv = ["sh", "-c", "echo 'not logged in' >&2; exit 1"].map(String::from);
        assert_eq!(ask(&argv, "x", None).unwrap_err().split_once(": ").unwrap().1, "not logged in");
        assert!(ask(&["nope-nope".into()], "x", None).unwrap_err().contains("not found"));
    }
}
