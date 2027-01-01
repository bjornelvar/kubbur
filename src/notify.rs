//! Deciding when a finished command is worth telling the user about. Where it is shown is
//! up to the tab (title mark) and macOS, which shows no notification while Kubbur is in front.

use std::time::Duration;

use crate::blocks::Block;
use crate::config::Config;
use crate::tab::format_duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub failed: bool,
}

/// Commands at least this slow are announced; None when `notify_after` is 0.
pub fn threshold(config: &Config) -> Option<Duration> {
    (config.notify_after > 0).then(|| Duration::from_secs(config.notify_after))
}

/// What to say about a block that just ended, if it ran for at least `min`.
pub fn describe(block: &Block, min: Duration) -> Option<Note> {
    let duration = block.duration.filter(|d| *d >= min)?;
    let title = subject(block.command.as_deref().unwrap_or_default());
    let took = format_duration(duration);
    Some(match block.exit.filter(|code| *code != 0) {
        Some(code) => Note { title, body: format!("Failed with exit {code} after {took}"), failed: true },
        None => Note { title, body: format!("Done in {took}"), failed: false },
    })
}

/// The program and its subcommand, like "cargo build". Never more: arguments can hold
/// passwords, and notifications end up on lock screens and shared displays.
pub fn subject(command: &str) -> String {
    let mut words = command.split_whitespace().skip_while(|w| w.contains('='));
    let Some(program) = words.next() else { return "Command".into() };
    let program = program.rsplit('/').next().unwrap_or(program);
    let plain = |w: &&str| w.len() <= 20 && w.starts_with(|c: char| c.is_ascii_lowercase()) && w.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    match words.next().filter(plain) {
        Some(sub) => format!("{program} {sub}"),
        None => program.to_string(),
    }
}

/// What stands for a running command in the title.
pub fn icon(command: &str) -> &'static str {
    let word = command.split_whitespace().find(|w| !w.contains('=') && !matches!(*w, "sudo" | "time" | "caffeinate"));
    match word.map_or("", |w| w.rsplit('/').next().unwrap_or(w)) {
        "docker" | "docker-compose" | "podman" | "colima" => "🐳",
        "ssh" | "mosh" => "🌐",
        "cargo" | "rustc" | "rustup" => "🦀",
        "python" | "python3" | "uv" | "pip" | "pytest" => "🐍",
        "npm" | "npx" | "pnpm" | "yarn" | "bun" | "node" => "📦",
        "git" | "gh" => "🌿",
        "vim" | "nvim" | "vi" | "nano" | "emacs" | "hx" => "📝",
        "make" | "cmake" | "ninja" | "xcodebuild" | "swift" | "go" => "🔨",
        "brew" => "🍺",
        "claude" => "🤖",
        _ => "⏳",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(command: &str, secs: Option<u64>, exit: Option<i32>) -> Block {
        Block {
            id: 0,
            command: Some(command.into()),
            started: None,
            duration: secs.map(Duration::from_secs),
            exit,
        }
    }

    const TEN: Duration = Duration::from_secs(10);

    #[test]
    fn running_programs_have_an_icon() {
        assert_eq!(icon("docker build -t app ."), "🐳");
        assert_eq!(icon("DOCKER_BUILDKIT=1 sudo /usr/local/bin/docker run app"), "🐳");
        assert_eq!(icon("sleep 9"), "⏳");
        assert_eq!(icon(""), "⏳");
    }

    #[test]
    fn short_and_unfinished_commands_are_silent() {
        assert_eq!(describe(&block("ls", Some(9), Some(0)), TEN), None);
        assert_eq!(describe(&block("sleep 99", None, None), TEN), None);
    }

    #[test]
    fn says_how_it_went() {
        let done = describe(&block("make -j8", Some(125), Some(0)), TEN).unwrap();
        assert_eq!((done.title.as_str(), done.body.as_str(), done.failed), ("make", "Done in 2m 05s", false));
        // Shells that report no status count as success.
        assert!(!describe(&block("make", Some(10), None), TEN).unwrap().failed);
        let bad = describe(&block("make", Some(125), Some(2)), TEN).unwrap();
        assert_eq!((bad.body.as_str(), bad.failed), ("Failed with exit 2 after 2m 05s", true));
    }

    #[test]
    fn the_title_never_shows_arguments() {
        for (command, title) in [
            ("cargo build --release", "cargo build"),
            ("RUST_LOG=x /usr/bin/make -j8", "make"),
            ("mysql -pSECRET db", "mysql"),
            ("curl https://user:SECRET@host", "curl"),
            ("TOKEN=SECRET", "Command"),
            ("\n  sleep 5\ndone", "sleep"),
            ("", "Command"),
        ] {
            assert_eq!(describe(&block(command, Some(30), Some(0)), TEN).unwrap().title, title);
        }
    }

    #[test]
    fn zero_turns_it_off() {
        let config = Config { notify_after: 0, ..Config::default() };
        assert_eq!(threshold(&config), None);
        assert_eq!(threshold(&Config::default()), Some(TEN));
    }

    #[test]
    fn what_a_command_is_called() {
        for (command, name) in [
            ("git push", "git push"),
            ("git push origin main", "git push"),
            ("git -C /secret push", "git"),
            ("git Push", "git"),
            ("npm run-script build", "npm run-script"),
            ("npm run:secret", "npm"),
            ("docker compose up", "docker compose"),
            ("make a-very-long-target-name-indeed", "make"),
            ("make", "make"),
            ("A=1 B=2 make all", "make all"),
            ("./run.sh now", "run.sh now"),
            ("ssh pi2", "ssh"),
            ("echo þ", "echo"),
            ("   ", "Command"),
        ] {
            assert_eq!(subject(command), name, "{command:?}");
        }
    }

    #[test]
    fn the_icon_is_that_of_the_program() {
        for (command, sign) in [
            ("ssh pi", "🌐"), ("cargo test", "🦀"), ("/usr/bin/python3 x.py", "🐍"), ("npm i", "📦"), ("git log", "🌿"), ("nvim x", "📝"),
            ("time make", "🔨"), ("sudo caffeinate brew update", "🍺"), ("claude", "🤖"), ("echo git", "⏳"), ("gitk", "⏳"), ("A=1", "⏳"),
        ] {
            assert_eq!(icon(command), sign, "{command}");
        }
    }

    #[test]
    fn the_time_it_has_to_take_is_exact() {
        let mut just = block("make", Some(10), Some(0));
        assert!(describe(&just, TEN).is_some());
        just.duration = just.duration.map(|d| d - Duration::from_nanos(1));
        assert!(describe(&just, TEN).is_none());
    }
}
