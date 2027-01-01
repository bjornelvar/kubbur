//! Remembers the open windows and tabs, so the next plain start can bring them back.
//! The file is a launch config, written whenever something relevant changes.

use std::fs::File;
use std::path::PathBuf;

use crate::config::{self, Launch, LaunchTab, LaunchWindow};
use crate::toml;

pub struct Saver {
    dir: PathBuf,
    /// Held for the life of the process. Without it, another copy owns the file.
    lock: Option<File>,
    /// What the file holds now, so unchanged state costs no write.
    last: String,
}

impl Saver {
    pub fn new(enabled: bool) -> Self {
        Self::at(config::data_dir(), enabled)
    }

    fn at(dir: PathBuf, enabled: bool) -> Self {
        let lock = enabled.then(|| take_lock(&dir)).flatten();
        Self { dir, lock, last: String::new() }
    }

    pub fn active(&self) -> bool {
        self.lock.is_some()
    }

    /// What was open last time, if anything usable.
    pub fn load(&self) -> Option<Launch> {
        if !self.active() {
            return None;
        }
        parse(&std::fs::read_to_string(self.dir.join("session.toml")).ok()?)
    }

    /// Writes `launch` unless the file already says so. No windows means nothing to restore.
    pub fn update(&mut self, launch: &Launch) {
        if !self.active() {
            return;
        }
        let text = render(launch);
        if text == self.last {
            return;
        }
        let path = self.dir.join("session.toml");
        let done = if text.is_empty() { remove(&path) } else { write_atomically(&path, &text) };
        match done {
            Ok(()) => self.last = text,
            Err(e) => crate::error!("could not save the open tabs: {e}"),
        }
    }
}

/// The last few tabs that were closed, for Cmd+Shift+T. Kept in memory only.
#[derive(Default)]
pub struct Closed(Vec<LaunchTab>);

impl Closed {
    const KEEP: usize = 10;

    pub fn push(&mut self, tab: LaunchTab) {
        if self.0.len() == Self::KEEP {
            self.0.remove(0);
        }
        self.0.push(tab);
    }

    /// The tab closed last.
    pub fn pop(&mut self) -> Option<LaunchTab> {
        self.0.pop()
    }
}

fn take_lock(dir: &std::path::Path) -> Option<File> {
    std::fs::create_dir_all(dir).ok()?;
    let file = File::options().create(true).append(true).open(dir.join("session.lock")).ok()?;
    // Not inherited by shells: Rust opens files close-on-exec.
    crate::sys::lock(&file).then_some(file)
}

fn remove(path: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Temporary file and rename, so a crash leaves the old or the new file, never half. Not
/// flushed to disk: on macOS that can take tens of milliseconds, and this runs on every `cd`.
fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("toml.tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(temp, path)
}

/// One window per group, tabs in order. Groups without tabs are left out.
pub fn build(groups: Vec<Vec<LaunchTab>>) -> Launch {
    let windows = groups.into_iter().filter(|g| !g.is_empty()).map(|tabs| LaunchWindow { tabs }).collect();
    Launch { windows }
}

pub fn render(launch: &Launch) -> String {
    let mut out = String::new();
    for window in &launch.windows {
        out += if out.is_empty() { "[[window]]\n" } else { "\n[[window]]\n" };
        for tab in &window.tabs {
            out += "\n[[window.tab]]\n";
            for (name, text) in [("title", &tab.title), ("dir", &tab.dir)] {
                if let Some(text) = text {
                    out += &format!("{name} = {}\n", toml::quote(text));
                }
            }
        }
    }
    out
}

/// Anything but a usable file gives None. Commands are dropped: they are never rerun.
pub fn parse(text: &str) -> Option<Launch> {
    let mut launch: Launch = toml::parse(text).ok()?;
    launch.windows.retain(|w| !w.tabs.is_empty());
    for tab in launch.windows.iter_mut().flat_map(|w| &mut w.tabs) {
        tab.run.clear();
    }
    (!launch.windows.is_empty()).then_some(launch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fuzz::{Rng, seeds};

    fn tab(title: Option<&str>, dir: Option<&str>) -> LaunchTab {
        LaunchTab { title: title.map(String::from), dir: dir.map(String::from), run: vec![] }
    }

    #[test]
    fn round_trips_odd_names() {
        let launch = build(vec![
            vec![tab(None, Some("/home/me/My Docs")), tab(Some("api \"v2\""), Some("/tmp/it's"))],
            vec![tab(Some("Þórður\nline two"), Some("/home/me/Möppur/Ævintýri\nnew\\line")), tab(None, None)],
        ]);
        let text = render(&launch);
        assert_eq!(parse(&text), Some(launch));
    }

    #[test]
    fn empty_fields_are_not_written() {
        let text = render(&build(vec![vec![tab(None, None)]]));
        assert_eq!(text, "[[window]]\n\n[[window.tab]]\n");
    }

    #[test]
    fn nothing_open_is_nothing_to_restore() {
        assert_eq!(render(&build(vec![])), "");
        assert_eq!(render(&build(vec![vec![]])), "");
        assert_eq!(parse(""), None);
    }

    #[test]
    fn broken_files_are_ignored() {
        assert_eq!(parse("[[window]\nnonsense"), None);
        assert_eq!(parse("window = 3"), None);
        assert_eq!(parse("[[window]]\n"), None);
    }

    #[test]
    fn commands_are_never_restored() {
        let launch = parse("[[window]]\n[[window.tab]]\ndir = \"/tmp\"\nrun = [\"rm -rf x\"]\n").unwrap();
        assert!(launch.windows[0].tabs[0].run.is_empty());
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kubbur-restore-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn writes_only_changes_and_clears() {
        let dir = temp("write");
        let mut saver = Saver::at(dir.clone(), true);
        assert!(saver.active() && saver.load().is_none());
        let launch = build(vec![vec![tab(None, Some("/tmp"))]]);
        saver.update(&launch);
        let path = dir.join("session.toml");
        assert_eq!(saver.load(), Some(launch.clone()));
        // Unchanged state must not touch the file.
        std::fs::remove_file(&path).unwrap();
        saver.update(&launch);
        assert!(!path.exists());
        saver.update(&build(vec![vec![tab(None, Some("/var"))]]));
        assert!(path.exists());
        saver.update(&build(vec![]));
        assert!(!path.exists() && saver.load().is_none());
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_last_ten_closed_tabs_come_back_newest_first() {
        let mut closed = Closed::default();
        assert!(closed.pop().is_none());
        for i in 0..12 {
            closed.push(tab(Some(&format!("t{i}")), Some("/tmp")));
        }
        let titles: Vec<_> = std::iter::from_fn(|| closed.pop()).map(|t| t.title.unwrap()).collect();
        assert_eq!(titles.len(), 10);
        assert_eq!((titles[0].as_str(), titles[9].as_str()), ("t11", "t2"));
    }

    #[test]
    fn only_one_copy_owns_the_file() {
        let dir = temp("lock");
        let first = Saver::at(dir.clone(), true);
        let mut second = Saver::at(dir.clone(), true);
        assert!(first.active() && !second.active());
        second.update(&build(vec![vec![tab(None, Some("/tmp"))]]));
        assert!(!dir.join("session.toml").exists() && second.load().is_none());
        drop(first);
        assert!(Saver::at(dir.clone(), true).active());
        assert!(!Saver::at(dir.clone(), false).active());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn any_names_come_back_the_same() {
        const PARTS: &[&str] = &["a", "/", " ", "\"", "'", "\\", "\n", "\r\n", "\t", "#", "[[window]]", "]", "=", "{}", "þ", "日本", "e\u{301}", "\u{0}", "\u{1b}[31m", "\u{7f}", "\u{85}", "\u{2028}", "\u{10ffff}", "%41", "$HOME", "~"];
        for seed in 1..=seeds(500) {
            let mut rng = Rng(seed);
            let text = |rng: &mut Rng| (rng.below(4) > 0).then(|| (0..rng.below(8)).map(|_| *rng.pick(PARTS)).collect::<String>());
            let launch = build((0..1 + rng.below(4)).map(|_| (0..1 + rng.below(4)).map(|_| tab(text(&mut rng).as_deref(), text(&mut rng).as_deref())).collect()).collect());
            assert_eq!(parse(&render(&launch)), Some(launch), "seed {seed}");
        }
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_no_trouble() {
        let dir = temp("blocked");
        std::fs::write(&dir, "a file where the folder should be").unwrap();
        let mut saver = Saver::at(dir.clone(), true);
        assert!(!saver.active() && saver.load().is_none());
        saver.update(&build(vec![vec![tab(None, Some("/tmp"))]]));
        std::fs::remove_file(&dir).unwrap();
        // One that is there but is no file.
        std::fs::create_dir_all(dir.join("session.toml/x")).unwrap();
        let mut saver = Saver::at(dir.clone(), true);
        assert!(saver.active() && saver.load().is_none());
        saver.update(&build(vec![vec![tab(None, Some("/tmp"))]]));
        saver.update(&build(vec![]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
