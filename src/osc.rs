//! Pulls shell-integration marks (OSC 133 and OSC 7) out of the PTY stream.
//!
//! The emulator core ignores these sequences, and we need to act on them at the
//! exact cursor position where they occur, so the stream is split around them.

use std::path::PathBuf;

/// A mark longer than this is not one of ours; hand it to the emulator as is.
const MAX_LEN: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
pub enum Mark {
    /// 133;A: a new prompt is about to be drawn.
    PromptStart,
    /// 133;B: the line editor is ready to receive keys.
    InputReady,
    /// 133;C;<command>: the command is about to run.
    CommandStart(String),
    /// 133;D;<status>: the command finished.
    CommandEnd(Option<i32>),
    /// OSC 7: the shell's working directory.
    Cwd(PathBuf),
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
        while let Some(offset) = memchr::memchr(0x1b, &buf[from..]) {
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
    let Some(end) = memchr::memchr2(0x07, 0x1b, body) else {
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
        b"A" => Some(Mark::PromptStart),
        b"B" => Some(Mark::InputReady),
        b"C" => Some(Mark::CommandStart(String::from_utf8_lossy(&unescape(args)).into_owned())),
        b"D" => Some(Mark::CommandEnd(std::str::from_utf8(args).ok().and_then(|s| s.parse().ok()))),
        _ => None,
    }
}

fn parse_cwd(body: &[u8]) -> Option<Mark> {
    use std::os::unix::ffi::OsStringExt;
    // file://host/path
    let rest = body.strip_prefix(b"file://")?;
    let slash = rest.iter().position(|b| *b == b'/')?;
    let path = unescape(&rest[slash..]);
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

    const STREAM: &[u8] = b"a\x1b[31mb\x1b]133;D;1\x07\x1b]7;file://mac/Users/b/My%20Dir\x07\x1b]133;A\x1b\\$ \
        \x1b]0;title\x07\x1b]133;C;echo 50%25; ls%0apwd\x07out";

    #[test]
    fn extracts_marks_and_keeps_everything_else() {
        let (data, marks) = run(&[STREAM]);
        assert_eq!(data, b"a\x1b[31mb$ \x1b]0;title\x07out");
        assert_eq!(marks, vec![
            (7, Mark::CommandEnd(Some(1))),
            (7, Mark::Cwd("/Users/b/My Dir".into())),
            (7, Mark::PromptStart),
            (19, Mark::CommandStart("echo 50%; ls\npwd".into())),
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
}
