//! Pulls shell-integration marks (OSC 133 and OSC 7) out of the PTY stream.
//!
//! The emulator core ignores these sequences, and we need to act on them at the
//! exact cursor position where they occur, so the stream is split around them.

use std::path::PathBuf;

use crate::term::parser::find;

/// What our own integration sends of a command at most, in characters before encoding.
const MAX_COMMAND: usize = 8000;

/// A mark longer than this is not one of ours; hand it to the emulator as is.
const MAX_LEN: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
pub enum Mark {
    /// 133;A: a new prompt is about to be drawn.
    PromptStart(Source),
    /// 133;B: the prompt is drawn and the line editor is ready to receive keys.
    InputReady,
    /// 133;C;cmdline_url=<command>: the command is about to run.
    CommandStart(Option<String>),
    /// 133;D;<status>: the command finished.
    CommandEnd(Option<i32>, Source),
    /// 133;N;<lines>, our own: a file of so many lines comes next, to be numbered. 133;N: that was it.
    Numbers(Option<u32>),
    /// OSC 7: the working directory of the shell on this machine.
    Cwd(PathBuf),
}

/// Which shell sent a mark.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// The one Kubbur started, on this machine.
    Local,
    /// Any other, such as the far end of an ssh session. Describes itself as
    /// "Linux/bash" when it is running our integration.
    Nested(Option<String>),
}

pub enum Segment<'a> {
    Data(&'a [u8]),
    Mark(Mark),
}

#[derive(Default)]
pub struct Scanner {
    pending: Vec<u8>,
}

enum Found {
    Other,
    Partial,
    Complete(usize, Option<Mark>),
}

impl Scanner {
    pub fn feed(&mut self, chunk: &[u8], mut emit: impl FnMut(Segment)) {
        if self.pending.is_empty() {
            self.process(chunk, &mut emit);
        } else {
            let mut buf = std::mem::take(&mut self.pending);
            buf.extend_from_slice(chunk);
            self.process(&buf, &mut emit);
        }
    }

    fn process(&mut self, buf: &[u8], emit: &mut impl FnMut(Segment)) {
        let mut start = 0;
        let mut from = 0;
        while let Some(offset) = find(&buf[from..], |b| b == 0x1b) {
            let esc = from + offset;
            match classify(&buf[esc..]) {
                Found::Other => from = esc + 1,
                Found::Partial => {
                    if esc > start {
                        emit(Segment::Data(&buf[start..esc]));
                    }
                    self.pending = buf[esc..].to_vec();
                    return;
                },
                Found::Complete(len, mark) => {
                    if esc > start {
                        emit(Segment::Data(&buf[start..esc]));
                    }
                    if let Some(mark) = mark {
                        emit(Segment::Mark(mark));
                    }
                    start = esc + len;
                    from = start;
                },
            }
        }
        if start < buf.len() {
            emit(Segment::Data(&buf[start..]));
        }
    }
}

fn classify(rest: &[u8]) -> Found {
    let mut prefix_len = None;
    for prefix in [&b"\x1b]133;"[..], &b"\x1b]7;"[..]] {
        if rest.starts_with(prefix) {
            prefix_len = Some(prefix.len());
        } else if prefix.starts_with(rest) {
            return Found::Partial;
        }
    }
    let Some(prefix_len) = prefix_len else { return Found::Other };

    let body = &rest[prefix_len..];
    let Some(end) = find(body, |b| b == 0x07 || b == 0x1b) else {
        return if rest.len() > MAX_LEN { Found::Other } else { Found::Partial };
    };
    let terminator = match (body[end], body.get(end + 1)) {
        (0x07, _) => 1,
        (_, Some(b'\\')) => 2,
        (_, None) => return Found::Partial,
        _ => return Found::Other,
    };
    let is_cwd = prefix_len == 4;
    let mark = if is_cwd { parse_cwd(&body[..end]) } else { parse_133(&body[..end]) };
    Found::Complete(prefix_len + end + terminator, mark)
}

fn parse_133(body: &[u8]) -> Option<Mark> {
    let (kind, args) = match body.iter().position(|b| *b == b';') {
        Some(i) => (&body[..i], &body[i + 1..]),
        None => (body, &b""[..]),
    };
    match kind {
        b"A" => Some(Mark::PromptStart(source(args))),
        b"B" => Some(Mark::InputReady),
        b"C" => {
            let command = args.strip_prefix(b"cmdline_url=").map(unescape);
            Some(Mark::CommandStart(command.map(|c| cut(String::from_utf8_lossy(&c).into_owned()))))
        },
        b"D" => {
            let status = args.split(|b| *b == b';').next().and_then(|s| std::str::from_utf8(s).ok()?.parse().ok());
            Some(Mark::CommandEnd(status, source(args)))
        },
        b"N" => Some(Mark::Numbers(std::str::from_utf8(args).ok().and_then(|n| n.parse().ok()))),
        _ => None,
    }
}

/// Kept for up to 20,000 blocks, so a program cannot make each one 64 KB.
fn cut(mut command: String) -> String {
    if let Some((end, _)) = command.char_indices().nth(MAX_COMMAND) {
        command.truncate(end);
    }
    command
}

fn source(args: &[u8]) -> Source {
    match args.split(|b| *b == b';').find_map(|a| a.strip_prefix(b"kubbur=")) {
        Some(b"local") => Source::Local,
        Some(name) => {
            // Comes from another machine and ends up in a question to the ask command: keep it plain.
            let name: String = name.iter().take(40).map(|b| *b as char).collect();
            let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || "/_-.".contains(c));
            Source::Nested(plain.then_some(name))
        },
        None => Source::Nested(None),
    }
}

fn parse_cwd(body: &[u8]) -> Option<Mark> {
    use std::os::unix::ffi::OsStringExt;
    // file:///path. A host name means the path may be on another machine, so skip those.
    let rest = body.strip_prefix(b"file://")?;
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    if rest.first() != Some(&b'/') {
        return None;
    }
    let path = unescape(rest);
    Some(Mark::Cwd(PathBuf::from(std::ffi::OsString::from_vec(path))))
}

/// Decode %XX escapes. Anything malformed is kept literally.
fn unescape(input: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%'
            && let (Some(hi), Some(lo)) = (
                input.get(i + 1).copied().and_then(hex),
                input.get(i + 2).copied().and_then(hex),
            )
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> (Vec<u8>, Vec<(usize, Mark)>) {
        let (mut data, mut marks) = (Vec::new(), Vec::new());
        let mut scanner = Scanner::default();
        for chunk in chunks {
            scanner.feed(chunk, |seg| match seg {
                Segment::Data(d) => data.extend_from_slice(d),
                Segment::Mark(m) => marks.push((data.len(), m)),
            });
        }
        (data, marks)
    }

    const STREAM: &[u8] = b"a\x1b[31mb\x1b]133;D;1;kubbur=local\x07\x1b]7;file:///Users/b/My%20Dir\x07\x1b]7;file://pi/home\x07\x1b]133;A;kubbur=Linux/bash\x1b\\$ \
        \x1b]0;title\x07\x1b]133;C;cmdline_url=echo 50%25; ls%0apwd\x07out";

    #[test]
    fn extracts_marks_and_keeps_everything_else() {
        let (data, marks) = run(&[STREAM]);
        assert_eq!(data, b"a\x1b[31mb$ \x1b]0;title\x07out");
        assert_eq!(marks, vec![
            (7, Mark::CommandEnd(Some(1), Source::Local)),
            (7, Mark::Cwd("/Users/b/My Dir".into())),
            (7, Mark::PromptStart(Source::Nested(Some("Linux/bash".into())))),
            (19, Mark::CommandStart(Some("echo 50%; ls\npwd".into()))),
        ]);
    }

    #[test]
    fn result_does_not_depend_on_chunking() {
        let whole = run(&[STREAM]);
        for split in 1..STREAM.len() {
            assert_eq!(run(&[&STREAM[..split], &STREAM[split..]]), whole, "split at {split}");
        }
        let bytes: Vec<&[u8]> = STREAM.chunks(1).collect();
        assert_eq!(run(&bytes), whole);
    }

    #[test]
    fn unterminated_mark_is_eventually_released() {
        let mut long = b"\x1b]133;C;".to_vec();
        long.resize(MAX_LEN + 100, b'x');
        let (data, marks) = run(&[&long, b"tail"]);
        assert!(marks.is_empty());
        assert_eq!(data.len(), long.len() + 4);
    }

    #[test]
    fn long_commands_are_cut_at_a_character() {
        let command = "é".repeat(MAX_COMMAND + 5);
        let (_, marks) = run(&[format!("\x1b]133;C;cmdline_url={command}\x07").as_bytes()]);
        assert_eq!(marks, vec![(0, Mark::CommandStart(Some("é".repeat(MAX_COMMAND))))]);
    }

    fn marks(input: &str) -> Vec<Mark> {
        run(&[input.as_bytes()]).1.into_iter().map(|(_, mark)| mark).collect()
    }

    #[test]
    fn what_each_mark_says() {
        let nested = |name: &str| Source::Nested(Some(name.into()));
        for (body, mark) in [
            ("133;A", Mark::PromptStart(Source::Nested(None))),
            ("133;A;kubbur=local", Mark::PromptStart(Source::Local)),
            ("133;A;aid=3;kubbur=local", Mark::PromptStart(Source::Local)),
            ("133;A;kubbur=Linux/bash;k=s", Mark::PromptStart(nested("Linux/bash"))),
            ("133;A;kubbur=", Mark::PromptStart(nested(""))),
            ("133;A;kubbur=a b", Mark::PromptStart(Source::Nested(None))),
            ("133;B", Mark::InputReady),
            ("133;B;x", Mark::InputReady),
            ("133;C", Mark::CommandStart(None)),
            ("133;C;other=x", Mark::CommandStart(None)),
            ("133;C;cmdline_url=", Mark::CommandStart(Some(String::new()))),
            ("133;C;cmdline_url=a;b=c", Mark::CommandStart(Some("a;b=c".into()))),
            ("133;D", Mark::CommandEnd(None, Source::Nested(None))),
            ("133;D;0", Mark::CommandEnd(Some(0), Source::Nested(None))),
            ("133;D;130;kubbur=Darwin/zsh", Mark::CommandEnd(Some(130), nested("Darwin/zsh"))),
            ("133;D;kubbur=local", Mark::CommandEnd(None, Source::Local)),
            ("133;N;12", Mark::Numbers(Some(12))),
            ("133;N", Mark::Numbers(None)),
            ("133;N;-1", Mark::Numbers(None)),
            ("7;file:///", Mark::Cwd("/".into())),
            ("7;file://localhost/a", Mark::Cwd("/a".into())),
            ("7;file:///%C3%BE%2f%3b", Mark::Cwd("/þ/;".into())),
        ] {
            for end in ["\x07", "\x1b\\"] {
                let (data, found) = run(&[format!("<\x1b]{body}{end}>").as_bytes()]);
                assert_eq!(data, b"<>", "{body}");
                assert_eq!(found.len(), 1, "{body}");
                assert_eq!(found[0], (1, clone(&mark)), "{body}");
            }
        }
    }

    fn clone(mark: &Mark) -> Mark {
        match mark {
            Mark::PromptStart(source) => Mark::PromptStart(source.clone()),
            Mark::InputReady => Mark::InputReady,
            Mark::CommandStart(command) => Mark::CommandStart(command.clone()),
            Mark::CommandEnd(exit, source) => Mark::CommandEnd(*exit, source.clone()),
            Mark::Numbers(lines) => Mark::Numbers(*lines),
            Mark::Cwd(path) => Mark::Cwd(path.clone()),
        }
    }

    #[test]
    fn what_is_not_a_mark_is_dropped_or_let_through() {
        // Known to be ours but senseless: gone.
        for body in ["133;", "133;Z", "133;AB", "7;", "7;/tmp", "7;file:/x", "7;file://pi/x", "7;http:///x"] {
            assert_eq!(run(&[format!("a\x1b]{body}\x07b").as_bytes()]), (b"ab".to_vec(), vec![]), "{body}");
        }
        // Somebody else's: as it came.
        for text in ["\x1b]1337;x\x07", "\x1b]1330;A\x07", "\x1b]77;x\x07", "\x1b]0;133;A\x07", "\x1b[133;7m", "\x1b]133;A\x1b[31m", "]133;A\x07"] {
            let (data, marks) = run(&[text.as_bytes()]);
            assert!(marks.is_empty() && data == text.as_bytes(), "{text:?}");
        }
    }

    #[test]
    fn escapes_in_a_command() {
        for (sent, command) in [
            ("%41%7e", "A~"), ("100%", "100%"), ("%", "%"), ("%4", "%4"), ("%zz", "%zz"), ("%%41", "%A"), ("%2541", "%41"),
            ("%0a%0A", "\n\n"), ("a+b", "a+b"), ("%ff", "\u{fffd}"), ("%e6%97%a5", "日"), ("日", "日"),
        ] {
            assert_eq!(marks(&format!("\x1b]133;C;cmdline_url={sent}\x07")), [Mark::CommandStart(Some(command.into()))], "{sent}");
        }
    }
}
