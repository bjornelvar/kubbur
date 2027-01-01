//! Reads settings from TOML. All of it but dates, which no setting is. More is let through than
//! the standard does, such as a table that is opened twice; what it allows means the same here.

use std::collections::BTreeMap;

pub type Result<T> = std::result::Result<T, String>;
type Table = Vec<(String, Item)>;

/// Nothing real goes this deep, and a file must not be able to use up the stack.
const DEEPEST: usize = 32;

/// A value and the line it starts on.
#[derive(Debug)]
pub struct Item {
    line: usize,
    value: Value,
}

#[derive(Debug)]
enum Value {
    Text(String),
    Whole(i128),
    Fraction(f64),
    Bool(bool),
    List(Vec<Item>),
    Table(Table),
}

/// Something a setting can be.
pub trait Read: Sized {
    const WHAT: &str;
    /// None when it is something else.
    fn pick(item: Item) -> Result<Option<Self>>;

    fn read(item: Item) -> Result<Self> {
        let line = item.line;
        Self::pick(item)?.ok_or_else(|| format!("line {line}: expected {}", Self::WHAT))
    }
}

pub fn parse<T: Read>(text: &str) -> Result<T> {
    let mut parser = Parser { rest: text.strip_prefix('\u{feff}').unwrap_or(text), line: 1, depth: 0 };
    T::read(Item { line: 1, value: Value::Table(parser.document()?) })
}

impl Read for String {
    const WHAT: &str = "text in quotes";
    fn pick(item: Item) -> Result<Option<Self>> {
        Ok(if let Value::Text(text) = item.value { Some(text) } else { None })
    }
}

impl Read for bool {
    const WHAT: &str = "true or false";
    fn pick(item: Item) -> Result<Option<Self>> {
        Ok(if let Value::Bool(on) = item.value { Some(on) } else { None })
    }
}

impl Read for f32 {
    const WHAT: &str = "a number";
    fn pick(item: Item) -> Result<Option<Self>> {
        Ok(match item.value {
            Value::Whole(n) => Some(n as f32),
            Value::Fraction(n) => Some(n as f32),
            _ => None,
        })
    }
}

macro_rules! whole {
    ($($type:ty: $what:literal),*) => {$(
        impl Read for $type {
            const WHAT: &str = $what;
            fn pick(item: Item) -> Result<Option<Self>> {
                Ok(if let Value::Whole(n) = item.value { n.try_into().ok() } else { None })
            }
        }
    )*};
}
whole!(u16: "a whole number from 0 to 65535", u64: "a whole number, 0 or more", usize: "a whole number, 0 or more");

impl<T: Read> Read for Option<T> {
    const WHAT: &str = T::WHAT;
    fn pick(item: Item) -> Result<Option<Self>> {
        Ok(T::pick(item)?.map(Some))
    }
}

impl<T: Read> Read for Vec<T> {
    const WHAT: &str = "a list in [ ]";
    fn pick(item: Item) -> Result<Option<Self>> {
        let Value::List(list) = item.value else { return Ok(None) };
        list.into_iter().map(T::read).collect::<Result<_>>().map(Some)
    }
}

impl<T: Read> Read for BTreeMap<String, T> {
    const WHAT: &str = "a table";
    fn pick(item: Item) -> Result<Option<Self>> {
        let Value::Table(table) = item.value else { return Ok(None) };
        table.into_iter().map(|(name, item)| Ok((name, T::read(item)?))).collect::<Result<_>>().map(Some)
    }
}

/// Reads a table into a struct with a default. A field can have another name in the file. A name
/// that is not listed is a mistake.
macro_rules! settings {
    ($type:ty: $($field:ident $($name:literal)?),*) => {
        impl $crate::toml::Read for $type {
            const WHAT: &str = "a table";
            fn pick(item: $crate::toml::Item) -> $crate::toml::Result<Option<Self>> {
                let Some(table) = item.table() else { return Ok(None) };
                let mut new = Self::default();
                for (name, item) in table {
                    $(if name == [$($name,)? stringify!($field)][0] {
                        new.$field = $crate::toml::Read::read(item)?;
                        continue;
                    })*
                    return Err(item.unknown(&name, &[$([$($name,)? stringify!($field)][0]),*]));
                }
                Ok(Some(new))
            }
        }
    };
}
pub(crate) use settings;

impl Item {
    pub fn table(self) -> Option<Table> {
        if let Value::Table(table) = self.value { Some(table) } else { None }
    }

    pub fn unknown(&self, name: &str, known: &[&str]) -> String {
        format!("line {}: unknown setting \"{name}\" (have: {})", self.line, known.join(", "))
    }
}

struct Parser<'a> {
    rest: &'a str,
    line: usize,
    /// Brackets we are inside of.
    depth: usize,
}

impl<'a> Parser<'a> {
    fn document(&mut self) -> Result<Table> {
        let mut root = Table::new();
        let mut path = Vec::new();
        loop {
            self.blank(true);
            match self.peek() {
                None => return Ok(root),
                Some('[') => {
                    self.next();
                    let list = self.eat("[");
                    path = self.key()?;
                    if !self.eat(if list { "]]" } else { "]" }) {
                        return self.error("expected ] after the name");
                    }
                    self.header(&mut root, &path, list)?;
                },
                Some(_) => {
                    let table = open(&mut root, &path, self.line)?;
                    self.pair(table)?;
                },
            }
            self.blank(false);
            self.comment();
            if !matches!(self.next(), None | Some('\n')) {
                return self.error("expected nothing more on this line");
            }
        }
    }

    /// `[path]` opens a table, `[[path]]` adds one to a list.
    fn header(&self, root: &mut Table, path: &[String], list: bool) -> Result<()> {
        let Some((name, parents)) = path.split_last() else { return Ok(()) };
        let parent = open(root, parents, self.line)?;
        let new = Item { line: self.line, value: Value::Table(Table::new()) };
        match (find(parent, name).map(|item| &mut item.value), list) {
            (None, false) => parent.push((name.clone(), new)),
            (None, true) => parent.push((name.clone(), Item { line: self.line, value: Value::List(vec![new]) })),
            (Some(Value::List(items)), true) => items.push(new),
            (Some(Value::Table(_)), false) => {},
            (Some(Value::List(_)), false) => return self.error(&format!("\"{name}\" is a list, which takes [[ ]]")),
            _ => return self.error(&format!("\"{name}\" is something else further up")),
        }
        Ok(())
    }

    /// `name = value`, also with dots in the name.
    fn pair(&mut self, table: &mut Table) -> Result<()> {
        let mut path = self.key()?;
        let name = path.pop().unwrap_or_default();
        if !self.eat("=") {
            return self.error(&format!("expected = after \"{name}\""));
        }
        self.blank(self.depth > 0);
        let item = self.value()?;
        let table = open(table, &path, item.line)?;
        if find(table, &name).is_some() {
            return Err(format!("line {}: \"{name}\" is there already", item.line));
        }
        table.push((name, item));
        Ok(())
    }

    fn key(&mut self) -> Result<Vec<String>> {
        let mut path = Vec::new();
        loop {
            self.blank(self.depth > 0);
            path.push(match self.peek() {
                Some('"' | '\'') => self.text()?,
                _ => self.word(|c| c.is_ascii_alphanumeric() || "_-".contains(c), "a name")?.to_string(),
            });
            self.blank(self.depth > 0);
            if path.len() > DEEPEST {
                return self.error("too many dots");
            }
            if !self.eat(".") {
                return Ok(path);
            }
        }
    }

    fn value(&mut self) -> Result<Item> {
        let line = self.line;
        let value = match self.peek() {
            Some('"' | '\'') => Value::Text(self.text()?),
            Some('[') => {
                let mut list = Vec::new();
                self.between("]", |p| {
                    list.push(p.value()?);
                    Ok(())
                })?;
                Value::List(list)
            },
            Some('{') => {
                let mut table = Table::new();
                self.between("}", |p| p.pair(&mut table))?;
                Value::Table(table)
            },
            _ => match self.word(|c| c.is_ascii_alphanumeric() || "_-+.:".contains(c), "a value")? {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                word => match number(&word.replace('_', "")) {
                    Some(number) => number,
                    None => return self.error(&format!("{word} is not a value; text goes in quotes")),
                },
            },
        };
        Ok(Item { line, value })
    }

    /// What is in brackets: one after another, with commas between them and maybe after the last.
    fn between(&mut self, close: &str, mut one: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        self.next();
        self.depth += 1;
        if self.depth > DEEPEST {
            return self.error("too many brackets");
        }
        let mut more = true;
        loop {
            self.blank(true);
            if self.eat(close) {
                self.depth -= 1;
                return Ok(());
            }
            if !more {
                return self.error(&format!("expected , or {close}"));
            }
            one(self)?;
            self.blank(true);
            more = self.eat(",");
        }
    }

    /// Text in either kind of quotes, one or three of them.
    fn text(&mut self) -> Result<String> {
        let line = self.line;
        let (quote, three) = if self.peek() == Some('"') { ("\"", "\"\"\"") } else { ("'", "'''") };
        let long = self.eat(three);
        if long {
            // A line break right after the quotes is not part of the text.
            let _ = self.eat("\r\n") || self.eat("\n");
        } else {
            self.eat(quote);
        }
        let mut out = String::new();
        loop {
            if self.eat(if long { three } else { quote }) {
                // The text may end in quotes of its own.
                while long && self.eat(quote) {
                    out.push_str(quote);
                }
                return Ok(out);
            }
            match self.next() {
                Some('\\') if quote == "\"" => self.escape(&mut out, long)?,
                Some(c) if long || c != '\n' => out.push(c),
                _ => return Err(format!("line {line}: the text has no {} at its end", if long { three } else { quote })),
            }
        }
    }

    /// What follows a backslash.
    fn escape(&mut self, out: &mut String, long: bool) -> Result<()> {
        out.push(match self.next() {
            Some('b') => '\u{8}',
            Some('t') => '\t',
            Some('n') => '\n',
            Some('f') => '\u{c}',
            Some('r') => '\r',
            Some('e') => '\u{1b}',
            Some(c @ ('"' | '\\')) => c,
            Some('x') => self.code(2)?,
            Some('u') => self.code(4)?,
            Some('U') => self.code(8)?,
            // At the end of a line: the text goes on at the next word.
            Some(' ' | '\t' | '\r' | '\n') if long => {
                while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    self.next();
                }
                return Ok(());
            },
            _ => return self.error("a \\ in \"text\" is written \\\\"),
        });
        Ok(())
    }

    /// A character by its number.
    fn code(&mut self, digits: usize) -> Result<char> {
        let code = self.rest.get(..digits).and_then(|d| char::from_u32(from_digits(d, 16)? as u32));
        let Some(c) = code else { return self.error("there is no such character") };
        self.rest = &self.rest[digits..];
        Ok(c)
    }

    fn word(&mut self, part: impl Fn(char) -> bool, what: &str) -> Result<&'a str> {
        let (word, rest) = self.rest.split_at(self.rest.find(|c| !part(c)).unwrap_or(self.rest.len()));
        if word.is_empty() {
            return self.error(&format!("expected {what}"));
        }
        self.rest = rest;
        Ok(word)
    }

    /// Skips white space, and with `lines` also line breaks and comments.
    fn blank(&mut self, lines: bool) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => {},
                Some('\r') if lines || self.rest.starts_with("\r\n") => {},
                Some('\n') if lines => {},
                Some('#') if lines => {
                    self.comment();
                    continue;
                },
                _ => return,
            }
            self.next();
        }
    }

    fn comment(&mut self) {
        if self.peek() == Some('#') {
            self.rest = &self.rest[self.rest.find('\n').unwrap_or(self.rest.len())..];
        }
    }

    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.rest = &self.rest[c.len_utf8()..];
        self.line += (c == '\n') as usize;
        Some(c)
    }

    fn eat(&mut self, what: &str) -> bool {
        let Some(rest) = self.rest.strip_prefix(what) else { return false };
        self.rest = rest;
        self.line += what.ends_with('\n') as usize;
        true
    }

    fn error<T>(&self, what: &str) -> Result<T> {
        Err(format!("line {}: {what}", self.line))
    }
}

/// Only digits: the standard library would take a sign before them.
fn from_digits(digits: &str, radix: u32) -> Option<i128> {
    digits.chars().all(|c| c.is_digit(radix)).then(|| i128::from_str_radix(digits, radix).ok()).flatten()
}

fn number(word: &str) -> Option<Value> {
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = word.strip_prefix(prefix) {
            return from_digits(digits, radix).map(Value::Whole);
        }
    }
    word.parse().map(Value::Whole).or_else(|_| word.parse().map(Value::Fraction)).ok()
}

fn find<'t>(table: &'t mut Table, name: &str) -> Option<&'t mut Item> {
    table.iter_mut().find(|(n, _)| n == name).map(|(_, item)| item)
}

/// The table at `path`, made if it is not there. In a list it is the last one.
fn open<'t>(mut table: &'t mut Table, path: &[String], line: usize) -> Result<&'t mut Table> {
    for name in path {
        let at = table.iter().position(|(n, _)| n == name).unwrap_or(table.len());
        if at == table.len() {
            table.push((name.clone(), Item { line, value: Value::Table(Table::new()) }));
        }
        let last = match &mut table[at].1.value {
            Value::Table(inner) => Some(inner),
            Value::List(list) => match list.last_mut().map(|item| &mut item.value) {
                Some(Value::Table(inner)) => Some(inner),
                _ => None,
            },
            _ => None,
        };
        table = last.ok_or_else(|| format!("line {line}: \"{name}\" is not a table"))?;
    }
    Ok(table)
}

/// `text` in quotes, so that it reads back the same.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04X}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fuzz::{Rng, seeds};

    #[derive(Debug, Default, PartialEq)]
    struct Test {
        text: String,
        list: Vec<String>,
        whole: u16,
        number: f32,
        on: Option<bool>,
        table: BTreeMap<String, u64>,
        tests: Vec<Test>,
    }
    settings!(Test: text, list, whole, number, on, table, tests "test");

    fn read(text: &str) -> Test {
        parse(text).unwrap_or_else(|e| panic!("{e} in\n{text}"))
    }

    #[test]
    fn text_in_every_kind_of_quotes() {
        for (quoted, text) in [
            (r#""a # \"b\" \\ \t \u00de \x41 \U0001F600""#, "a # \"b\" \\ \t Þ A 😀"),
            (r#"'C:\new "x"'"#, r#"C:\new "x""#),
            ("''", ""),
            ("\"\"\"\none\n two \\\n   three\"\"\"\"", "one\n two three\""),
            ("\'\'\'\r\nit''s \\n\'\'\'", "it''s \\n"),
        ] {
            assert_eq!(read(&format!("text = {quoted} # comment")).text, text);
        }
    }

    #[test]
    fn numbers_and_switches() {
        for (written, number) in [("13", 13.0), ("+1_000", 1000.0), ("0x1F", 31.0), ("0o17", 15.0), ("0b11", 3.0), ("-0", 0.0)] {
            let test = read(&format!("number = {written}\nwhole={written}"));
            assert_eq!((test.number, test.whole), (number, number as u16));
        }
        assert_eq!(read("number = 1.5e1").number, 15.0);
        assert_eq!(read("on = true").on, Some(true));
        assert_eq!(read("").on, None);
    }

    #[test]
    fn lists_and_tables_in_every_form() {
        assert_eq!(read("list = [ # one\n 'a', \"b\"\n , # two\n]\r\non = false").list, ["a", "b"]);
        let table = BTreeMap::from([("a b".into(), 1), ("c".into(), 2)]);
        for text in ["[table]\n'a b' = 1\nc = 2", "table.\"a b\" = 1\ntable . c = 2", "table = { 'a b' = 1,\n c = 2, }"] {
            assert_eq!(read(text).table, table);
        }
        let nested = read("[[test]]\nwhole = 1\n[[test.test]]\n[test.test.table]\nx = 1\n[[test.test]]\n\n[[test]]\n");
        assert_eq!((nested.tests.len(), nested.tests[0].tests.len(), nested.tests[0].tests[0].table["x"]), (2, 2, 1));
        assert_eq!(read("test = [{ whole = 1, test = [{ table.x = 1 }, {}] }, {}]"), nested);
    }

    #[test]
    fn mistakes_name_their_line() {
        for (text, line, about) in [
            ("\n\nwhole = 1\nwhole = 2", 4, "already"),
            ("\nlist = [\n'a'\n'b']", 4, "expected ,"),
            ("text = 'a\nb'", 1, "end"),
            ("text = \"\"\"a\n\n", 1, "end"),
            ("text = \"\\q\"", 1, "\\\\"),
            ("text = \"\\ud800\"", 1, "character"),
            ("\ntext = kubbur", 2, "quotes"),
            ("text = 3", 1, "text in quotes"),
            ("list = [\n1]", 2, "text in quotes"),
            ("whole = 65536", 1, "65535"),
            ("whole = 1.5", 1, "whole number"),
            ("on = 1", 1, "true or false"),
            ("number = 1 2", 1, "nothing more"),
            ("\n[tabel]", 2, "have: text, list, whole, number, on, table, test"),
            ("[[test]]\n[test]", 2, "[[ ]]"),
            ("[table]\n[[table]]", 2, "something else"),
            ("text = 'a'\n[text.b]", 2, "not a table"),
            ("[test", 1, "]"),
            ("text", 1, "="),
        ] {
            let error = parse::<Test>(text).unwrap_err();
            assert!(error.starts_with(&format!("line {line}: ")) && error.contains(about), "{text:?}: {error}");
        }
    }

    #[test]
    fn deep_nesting_is_a_mistake_not_a_crash() {
        for text in [format!("list = {}", "[".repeat(100_000)), format!("[a{}]", ".a".repeat(100_000)), "test=[{".repeat(100_000)] {
            assert!(parse::<Test>(&text).unwrap_err().contains("too many"));
        }
    }

    #[test]
    fn quoted_text_reads_back() {
        let text = "a \"b\" 'c' \\ \n\r\t\0\u{7f}\u{85} Þ 😀";
        assert_eq!(read(&format!("text = {}", quote(text))).text, text);
    }

    #[test]
    fn a_plus_sign_is_no_digit() {
        for text in ["text = \"\\u+041\"", "text = \"\\x+1\"", "whole = 0x+1F", "whole = 0x-1", "whole = 0b+1", "whole = 0x"] {
            assert!(parse::<Test>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn values_that_look_like_others() {
        // (number, whole, text) that can be read from it, if any.
        for (value, number, whole, text) in [
            ("1", true, true, false), ("1.0", true, false, false), ("-1", true, false, false), ("1e3", true, false, false), ("'1'", false, false, true),
            ("true", false, false, false), ("[]", false, false, false), ("{}", false, false, false), ("2024-01-01", false, false, false), ("True", false, false, false),
            ("1,", false, false, false), ("", false, false, false), ("#", false, false, false), ("''''", false, false, false), ("--1", false, false, false),
        ] {
            let reads = |name| parse::<Test>(&format!("{name} = {value}")).is_ok();
            assert_eq!((reads("number"), reads("whole"), reads("text")), (number, whole, text), "{value}");
        }
    }

    /// The same settings written by someone with other habits each time.
    fn written(rng: &mut Rng, test: &Test, path: &str, out: &mut String) {
        let end = |rng: &mut Rng| *rng.pick(&["\n", "\r\n", "  # why = 'not'\n", "\n\n# [table]\n\t", "\n"]);
        let equals = |rng: &mut Rng| *rng.pick(&[" = ", "=", "\t=  "]);
        let text = |rng: &mut Rng, text: &str| {
            let plain = !text.contains(['\'', '\n', '\r']);
            match rng.below(3) {
                0 if plain => format!("'{text}'"),
                1 if !text.contains("'''") && !text.contains('\r') && !text.ends_with('\'') => format!("'''\n{text}'''"),
                _ => quote(text),
            }
        };
        let list: Vec<String> = test.list.iter().map(|item| text(rng, item)).collect();
        let list = list.join(rng.pick(&[", ", ",", "\n , # one\n"])) + if !list.is_empty() && rng.below(2) == 0 { ",\n" } else { "" };
        let whole = match rng.below(3) {
            0 => format!("0x{:x}", test.whole),
            1 => format!("+{}", test.whole),
            _ => test.whole.to_string(),
        };
        let mut lines = vec![format!("text{}{}", equals(rng), text(rng, &test.text)), format!("list{}[{list}]", equals(rng)), format!("whole{}{whole}", equals(rng)), format!("\"number\"{}{:?}", equals(rng), test.number)];
        lines.extend(test.on.map(|on| format!("on{}{on}", equals(rng))));
        let pairs: Vec<(String, u64)> = test.table.iter().map(|(name, n)| (quote(name), *n)).collect();
        let form = rng.below(3);
        if form == 0 {
            lines.push(format!("table = {{{}}}", pairs.iter().map(|(name, n)| format!("{name} = {n}")).collect::<Vec<_>>().join(", ")));
        } else if form == 1 {
            lines.extend(pairs.iter().map(|(name, n)| format!("table . {name}{}{n}", equals(rng))));
        }
        for i in (1..lines.len()).rev() {
            lines.swap(i, rng.below(i + 1));
        }
        for line in lines {
            *out += &(line + end(rng));
        }
        if form == 2 {
            *out += &format!("[{path}table]{}", end(rng));
            for (name, n) in pairs {
                *out += &format!("{name} = {n}{}", end(rng));
            }
        }
        for inner in &test.tests {
            *out += &format!("[[ {path}test ]]{}", end(rng));
            written(rng, inner, &format!("{path}test."), out);
        }
    }

    fn random(rng: &mut Rng, depth: usize) -> Test {
        const PARTS: &[&str] = &["a", "b c", "#", "'", "\"", "\\", "\n", "\r", "\t", "þ", "日", "=", "]", "\u{0}", "'''", "\"\"\"", "\\n", " "];
        let text = |rng: &mut Rng| (0..rng.below(5)).map(|_| *rng.pick(PARTS)).collect::<String>();
        Test {
            text: text(rng),
            list: (0..rng.below(4)).map(|_| text(rng)).collect(),
            whole: rng.next() as u16,
            number: rng.below(1000) as f32 / 8.0,
            on: [None, Some(true), Some(false)][rng.below(3)],
            table: (0..rng.below(4)).map(|_| (text(rng), rng.next() >> 1)).collect(),
            tests: (0..if depth > 0 { rng.below(3) } else { 0 }).map(|_| random(rng, depth - 1)).collect(),
        }
    }

    #[test]
    fn settings_come_back_however_they_are_written() {
        for seed in 1..=seeds(1000) {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let test = random(&mut rng, 2);
            let mut text = String::new();
            written(&mut rng, &test, "", &mut text);
            let found = parse::<Test>(&text).unwrap_or_else(|e| panic!("seed {seed}: {e} in\n{text}"));
            assert_eq!(found, test, "seed {seed}:\n{text}");
        }
    }
}
