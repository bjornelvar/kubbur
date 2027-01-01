//! Bytes as text, for the clipboard sequence and the files sent along with ssh.

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let all = chunk.iter().enumerate().fold(0, |all, (n, b)| all | (*b as usize) << (16 - 8 * n));
        for n in 0..4 {
            out.push(if n <= chunk.len() { DIGITS[all >> (18 - 6 * n) & 63] as char } else { '=' });
        }
    }
    out
}

/// None if it is not base64. The `=` at the end may be left out, as some programs do.
pub fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let length = text.iter().rposition(|b| *b != b'=').map_or(0, |last| last + 1);
    if text.len() - length > 2 || length % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(length / 4 * 3 + 2);
    for chunk in text[..length].chunks(4) {
        let mut all = 0u32;
        for (n, digit) in chunk.iter().enumerate() {
            let value = match digit {
                b'A'..=b'Z' => digit - b'A',
                b'a'..=b'z' => digit - b'a' + 26,
                b'0'..=b'9' => digit - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            all |= (value as u32) << (18 - 6 * n);
        }
        out.extend(&all.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fuzz::{Rng, seeds};

    #[test]
    fn there_and_back() {
        for (bytes, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("þæö?~", "w77DpsO2P34=")] {
            assert_eq!(encode(bytes.as_bytes()), text);
            assert_eq!(decode(text.as_bytes()).unwrap(), bytes.as_bytes());
            assert_eq!(decode(text.trim_end_matches('=').as_bytes()).unwrap(), bytes.as_bytes());
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode(encode(&all).as_bytes()).unwrap(), all);
    }

    #[test]
    fn not_base64() {
        for text in ["Z", "Zm9vZ", "Zm 9", "Zm9v====", "Zg=a", "?"] {
            assert_eq!(decode(text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn any_bytes_come_back_and_any_text_is_taken_or_refused() {
        for seed in 1..=seeds(500) {
            let mut rng = Rng(seed);
            let bytes: Vec<u8> = (0..rng.below(200)).map(|_| rng.next() as u8).collect();
            let text = encode(&bytes);
            assert!(text.len() == bytes.len().div_ceil(3) * 4 && text.is_ascii(), "seed {seed}");
            assert_eq!(decode(text.as_bytes()).as_ref(), Some(&bytes), "seed {seed}");
            // Whatever is taken says the same when it is written again, but for bits that do not count.
            let odd: Vec<u8> = (0..rng.below(12)).map(|_| *rng.pick(b"AZaz09+/==- \n")).collect();
            if let Some(bytes) = decode(&odd) {
                assert_eq!(decode(encode(&bytes).as_bytes()), Some(bytes), "seed {seed}: {odd:?}");
            }
        }
    }
}
