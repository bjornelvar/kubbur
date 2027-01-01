//! Says when there is a newer Kubbur, which `/update` (shell/kubbur.zsh) installs. GitHub is asked
//! in the background once Kubbur is open, and the answer is kept for the next start.

use std::path::{Path, PathBuf};
use std::process::Command;

const LATEST: &str = "https://github.com/bjornelvar/kubbur/releases/latest";

fn file() -> PathBuf {
    crate::config::data_dir().join("newest-version")
}

/// A line for the first tab, if the last look found something newer than this.
pub fn notice() -> Option<String> {
    text(&std::fs::read_to_string(file()).ok()?, crate::VERSION)
}

/// Failing is fine: the next start looks again.
pub fn look() {
    std::thread::spawn(|| {
        let args = ["-fsSLI", "-m", "20", "-o", "/dev/null", "-w", "%{url_effective}", LATEST];
        let Ok(out) = Command::new("/usr/bin/curl").args(args).output() else { return };
        if let Some(version) = released(&String::from_utf8_lossy(&out.stdout)).filter(|_| out.status.success()) {
            save(&file(), version);
        }
    });
}

fn save(path: &Path, version: &str) {
    if let Err(e) = std::fs::write(path, version) {
        crate::error!("could not save the newest version: {e}");
    }
}

/// The version at the end of the address GitHub sends `LATEST` on to.
fn released(url: &str) -> Option<&str> {
    url.rsplit_once("/v").map(|(_, version)| version).filter(|v| numbers(v).is_some())
}

/// Only numbers get through, so nothing else can reach the screen.
fn numbers(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}

/// `running` can have more after the number, as `VERSION` does.
fn text(newest: &str, running: &str) -> Option<String> {
    let newer = numbers(newest)? > numbers(running.split(' ').next()?)?;
    newer.then(|| format!("\x1b[2mKubbur {newest} is out: /update\x1b[0m\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_version_is_mentioned() {
        let running = "0.9.0 build 27 (main 02e7277)";
        assert_eq!(text("0.10.0", running).as_deref(), Some("\x1b[2mKubbur 0.10.0 is out: /update\x1b[0m\r\n"));
        for newest in ["0.9.0", "0.8.9", "", "1.x", "\x1b[2J9.0.0"] {
            assert_eq!(text(newest, running), None, "{newest}");
        }
        assert!(text("99.0.0", crate::VERSION).is_some());
    }

    #[test]
    fn the_version_is_read_from_the_address() {
        assert_eq!(released("https://github.com/bjornelvar/kubbur/releases/tag/v0.6.0"), Some("0.6.0"));
        // No releases, or a page in between, such as a Wi-Fi login.
        for url in ["https://github.com/bjornelvar/kubbur/releases", "https://wifi.example/v2/login", ""] {
            assert_eq!(released(url), None, "{url}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        for (newest, running, newer) in [
            ("0.9.1", "0.9.0 dev", true),
            ("0.10.0", "0.9.9", true),
            ("1.0.0", "0.99.99", true),
            ("1.0.0", "1.0.0 build 3", false),
            ("0.9", "0.10", false),
            ("0.9.0.1", "0.9.0", true),
            ("0.9", "0.9.0", false),
            ("4294967296.0", "0.9.0", false),
            ("0.9.1\n", "0.9.0", false),
            ("-1.0", "0.9.0", false),
            ("9.0.0", "", false),
        ] {
            assert_eq!(text(newest, running).is_some(), newer, "{newest} {running}");
        }
    }
}
