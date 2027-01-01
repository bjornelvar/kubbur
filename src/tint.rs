//! A background of its own for each machine you ssh into, and for folders you give one.

use std::path::Path;

use crate::config::{self, Rgb};
use crate::tab::mix;

/// Mixed into the theme's background. Neighbours differ in lightness too, as hues alone are hard
/// to tell apart this faint. No red: that is left for you to give to a machine that matters.
const COLOURS: [Rgb; 12] = [
    [0xff, 0x93, 0x36], [0x9c, 0x4b, 0x00], [0xd2, 0xc2, 0x00], [0x35, 0x76, 0x00], [0x00, 0xe1, 0x90], [0x00, 0x81, 0x74],
    [0x00, 0xda, 0xff], [0x00, 0x68, 0xc3], [0x8a, 0xb5, 0xff], [0x6f, 0x41, 0xc1], [0xf6, 0x8f, 0xff], [0xab, 0x1d, 0x72],
];
const STRENGTH: f32 = 0.18;

/// What the config says about tints.
#[derive(Debug, Clone, PartialEq)]
pub struct Tints {
    /// Every host gets a colour, not just the listed ones.
    pub hosts: bool,
    /// Backgrounds by host name or folder.
    pub listed: Vec<(String, Rgb)>,
}

impl Tints {
    /// The background for a machine, or here for a folder. None is the theme's own.
    pub fn background(&self, plain: Rgb, host: Option<&str>, dir: Option<&Path>) -> Option<Rgb> {
        let Some(host) = host else {
            // The innermost folder counts. Names of hosts are no part of any full path.
            let inside = self.listed.iter().filter(|(place, _)| dir.is_some_and(|dir| dir.starts_with(place)));
            return inside.max_by_key(|(place, _)| Path::new(place).components().count()).map(|(_, colour)| *colour);
        };
        let listed = self.listed.iter().find(|(place, _)| place == host).map(|(_, colour)| *colour);
        listed.or_else(|| self.hosts.then(|| mix(plain, COLOURS[slot(host, &config::ssh_hosts())], STRENGTH)))
    }
}

/// Which colour a host gets: the one its name hashes to, or the next one free. Those in
/// ~/.ssh/config choose in file order, so a new one at the end leaves the others alone.
fn slot(host: &str, known: &[String]) -> usize {
    let count = COLOURS.len();
    let mut taken = [false; COLOURS.len()];
    // FNV-1a. The standard library's hash may change with the compiler, and the colours with it.
    let hash = |name: &str| name.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let first = |name: &str| (hash(name) % count as u64) as usize;
    for name in known {
        let slot = (0..count).map(|i| (first(name) + i) % count).find(|i| !taken[*i]).unwrap_or(first(name));
        if name == host {
            return slot;
        }
        taken[slot] = true;
    }
    first(host)
}

/// The machine an ssh command line goes to, as it was typed but without the user.
pub fn host(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace().skip_while(|w| w.contains('='));
    if !matches!(words.next()?.rsplit('/').next()?, "ssh" | "mosh") {
        return None;
    }
    while let Some(word) = words.next() {
        let Some(flags) = word.strip_prefix('-') else {
            let place = word.strip_prefix("ssh://").map_or(word, |url| url.split([':', '/']).next().unwrap_or(url));
            return place.rsplit('@').next().filter(|host| !host.is_empty());
        };
        // The first flag that takes a value takes the rest of the word, or else the next one.
        if flags.find(|c| "BbcDEeFIiJLlmoPpRSw".contains(c)).is_some_and(|at| at + 1 == flags.len()) {
            words.next();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Rgb = [0x15, 0x18, 0x1c];

    #[test]
    fn the_host_is_found_in_the_command() {
        for (command, expected) in [
            ("ssh pi", Some("pi")),
            ("ssh bjossi@pi", Some("pi")),
            ("ssh -p 2222 -i ~/.ssh/key pi", Some("pi")),
            ("ssh -p2222 -4A pi uptime -p x", Some("pi")),
            ("ssh -vvL 80:localhost:80 pi", Some("pi")),
            ("ssh ssh://me@pi:22", Some("pi")),
            ("TERM=xterm /usr/bin/ssh pi", Some("pi")),
            ("mosh pi", Some("pi")),
            ("ssh", None),
            ("ssh -V", None),
            ("ssh -p", None),
            ("ssh-keygen pi", None),
            ("vim ssh", None),
            ("", None),
        ] {
            assert_eq!(host(command), expected, "{command}");
        }
    }

    #[test]
    fn hosts_in_the_config_do_not_share_a_colour() {
        let mut known: Vec<String> = (0..COLOURS.len()).map(|i| format!("host{i}")).collect();
        let slots = |known: &[String]| known.iter().map(|h| slot(h, known)).collect::<Vec<_>>();
        let before = slots(&known);
        let mut sorted = before.clone();
        sorted.sort();
        assert_eq!(sorted, (0..COLOURS.len()).collect::<Vec<_>>());
        // One more has to share, and does not move the others.
        known.push("late".into());
        assert_eq!(slots(&known)[..before.len()], before);
        // A host that is not in the file has a colour too, always the same.
        assert_eq!(slot("elsewhere", &known), slot("elsewhere", &[]));
    }

    #[test]
    fn listed_colours_come_first() {
        let red = [0x2a, 0x15, 0x15];
        let blue = [0x15, 0x20, 0x2a];
        let listed = vec![("pi".into(), red), ("/w".into(), blue), ("/w/deep".into(), red)];
        let tints = Tints { hosts: true, listed: listed.clone() };
        let dir = |dir: &str| tints.background(PLAIN, None, Some(Path::new(dir)));
        assert_eq!(tints.background(PLAIN, Some("pi"), Some(Path::new("/w"))), Some(red));
        assert_eq!((dir("/w"), dir("/w/a/b"), dir("/w/deep/a")), (Some(blue), Some(blue), Some(red)));
        assert_eq!((dir("/wide"), dir("/")), (None, None));
        let other = tints.background(PLAIN, Some("nas"), Some(Path::new("/w")));
        assert!(other.is_some_and(|c| c != PLAIN && c != blue));
        // Turned off, the machine still does not look like the folder it was reached from.
        let off = Tints { hosts: false, listed };
        assert_eq!(off.background(PLAIN, Some("nas"), Some(Path::new("/w"))), None);
        assert_eq!(off.background(PLAIN, Some("pi"), None), Some(red));
    }

    #[test]
    fn hosts_of_every_form() {
        for (command, expected) in [
            ("ssh -l me pi", Some("pi")),
            ("ssh -o User=me -J jump pi", Some("pi")),
            ("ssh -oUser=me pi", Some("pi")),
            ("ssh -Jjump,other pi", Some("pi")),
            ("ssh -tt pi top", Some("pi")),
            ("ssh me@host@pi", Some("pi")),
            ("ssh ssh://pi/", Some("pi")),
            ("ssh fe80::1", Some("fe80::1")),
            ("ssh me@", None),
            ("  ssh   pi  ", Some("pi")),
            ("sudo ssh pi", None),
            ("sshfs pi:/x y", None),
            ("A=1", None),
        ] {
            assert_eq!(host(command), expected, "{command}");
        }
    }

    #[test]
    fn a_tint_can_be_told_from_every_theme() {
        for (name, theme) in &config::THEMES {
            let tints = Tints { hosts: true, listed: Vec::new() };
            for host in ["pi", "nas", "vps", "a", "b", "c", "d", "e", "f"] {
                let tint = tints.background(theme.background, Some(host), None).unwrap();
                let far: i32 = (0..3).map(|i| (tint[i] as i32 - theme.background[i] as i32).abs()).sum();
                assert!(far >= 12, "{host} in {name}: {tint:?}");
                // And the same each time.
                assert_eq!(tints.background(theme.background, Some(host), None), Some(tint));
            }
        }
    }
}
