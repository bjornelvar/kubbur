//! An Icelandic word above the first prompt of the day, the same one for everybody.

use std::path::Path;

use crate::config;

/// The word, how to say it roughly, how to say it exactly, and what it means, with tabs between.
/// The list starts over at its end.
const WORDS: &str = include_str!("words.txt");

/// Today's word ready to print, or nothing if it has been shown.
pub fn today() -> Option<String> {
    once(&config::data_dir(), day())
}

/// Days since 1970 by the clock on the wall.
fn day() -> i64 {
    // SAFETY: both are given valid pointers, and a zeroed tm is a valid one to fill in.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut local = std::mem::zeroed::<libc::tm>();
        libc::localtime_r(&now, &mut local);
        (now + local.tm_gmtoff).div_euclid(86_400)
    }
}

fn once(dir: &Path, day: i64) -> Option<String> {
    let path = dir.join("word-shown");
    let today = day.to_string();
    if std::fs::read_to_string(&path).is_ok_and(|shown| shown == today) {
        return None;
    }
    // If this fails the word shows again, which does no harm.
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, today));
    Some(text(day))
}

fn text(day: i64) -> String {
    let count = WORDS.lines().count() as i64;
    let line = WORDS.lines().nth(day.rem_euclid(count) as usize).unwrap_or_default();
    let mut fields = line.split('\t');
    let [word, say, ipa, meaning] = std::array::from_fn(|_| fields.next().unwrap_or_default());
    format!("\x1b[1;33m{word}\x1b[0;2m · {say} · {ipa}\x1b[0m\r\n{meaning}\r\n")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_word_is_complete_and_there_once() {
        let mut seen = HashSet::new();
        for line in WORDS.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            assert!(fields.len() == 4 && fields.iter().all(|f| !f.is_empty() && f.trim() == *f), "{line}");
            assert!(!line.chars().any(|c| c.is_control() && c != '\t'), "{line}");
            assert!(fields[2].starts_with("[ˈ") && fields[2].ends_with(']'), "{line}");
            assert!(seen.insert(fields[0]), "{} is there twice", fields[0]);
        }
    }

    #[test]
    fn each_day_has_its_word() {
        let count = WORDS.lines().count() as i64;
        assert_eq!(text(0), text(0));
        assert_ne!(text(0), text(1));
        assert_eq!(text(3), text(3 + count));
        // Clocks can be wrong.
        for day in [-1, i64::MIN, i64::MAX] {
            assert!(text(day).ends_with("\r\n"));
        }
    }

    #[test]
    fn it_shows_once_a_day() {
        let dir = std::env::temp_dir().join(format!("kubbur-word-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(once(&dir, 7), Some(text(7)));
        assert_eq!(once(&dir, 7), None);
        assert_eq!(once(&dir, 8), Some(text(8)));
        let _ = std::fs::remove_dir_all(&dir);
        // Nowhere to remember it: shown again rather than not at all.
        std::fs::write(&dir, "").unwrap();
        assert!(once(&dir, 8).is_some() && once(&dir, 8).is_some());
        let _ = std::fs::remove_file(dir);
    }
}
