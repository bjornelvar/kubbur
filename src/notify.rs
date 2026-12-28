//! Deciding when a finished command is worth telling the user about. Where it is shown is
//! up to the tab (title mark) and macOS, which shows no notification while Kubbur is in front.

use std::time::Duration;

use crate::blocks::Block;
use crate::config::Config;
use crate::tab::format_duration;

/// Longest command text shown as a notification title.
const TITLE_CHARS: usize = 60;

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
    let first = block.command.as_deref().and_then(|c| c.lines().map(str::trim).find(|l| !l.is_empty()));
    let mut title: String = first.unwrap_or("Command").chars().take(TITLE_CHARS).collect();
    if first.is_some_and(|f| f.chars().count() > TITLE_CHARS) {
        title.push('…');
    }
    let took = format_duration(duration);
    Some(match block.exit.filter(|code| *code != 0) {
        Some(code) => Note { title, body: format!("Failed with exit {code} after {took}"), failed: true },
        None => Note { title, body: format!("Done in {took}"), failed: false },
    })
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
    fn short_and_unfinished_commands_are_silent() {
        assert_eq!(describe(&block("ls", Some(9), Some(0)), TEN), None);
        assert_eq!(describe(&block("sleep 99", None, None), TEN), None);
    }

    #[test]
    fn says_how_it_went() {
        let done = describe(&block("make -j8", Some(125), Some(0)), TEN).unwrap();
        assert_eq!((done.title.as_str(), done.body.as_str(), done.failed), ("make -j8", "Done in 2m 05s", false));
        // Shells that report no status count as success.
        assert!(!describe(&block("make", Some(10), None), TEN).unwrap().failed);
        let bad = describe(&block("make", Some(125), Some(2)), TEN).unwrap();
        assert_eq!((bad.body.as_str(), bad.failed), ("Failed with exit 2 after 2m 05s", true));
    }

    #[test]
    fn the_title_is_the_first_line_cut_short() {
        let multi = describe(&block("\n  for i in 1 2; do\n sleep 5\ndone", Some(30), Some(0)), TEN).unwrap();
        assert_eq!(multi.title, "for i in 1 2; do");
        let long = describe(&block(&"x".repeat(100), Some(30), Some(0)), TEN).unwrap();
        assert_eq!(long.title.chars().count(), TITLE_CHARS + 1);
        assert!(long.title.ends_with('…'));
        assert_eq!(describe(&block("", Some(30), Some(0)), TEN).unwrap().title, "Command");
    }

    #[test]
    fn zero_turns_it_off() {
        let config = Config { notify_after: 0, ..Config::default() };
        assert_eq!(threshold(&config), None);
        assert_eq!(threshold(&Config::default()), Some(TEN));
    }
}
