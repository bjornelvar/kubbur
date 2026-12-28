//! Config file, themes and launch configs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::tint::Tints;

pub const EXAMPLE: &str = include_str!("../examples/config.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub theme: String,
    pub scrollback: usize,
    /// Reopen the windows and tabs that were open when Kubbur quit.
    pub restore: bool,
    /// "none", "left", "right" or "both".
    pub option_as_alt: String,
    /// Seconds a command must have run for its end to be announced when its tab is not in front. 0 is off.
    pub notify_after: u64,
    /// An Icelandic word in the first tab of the day.
    pub word_of_the_day: bool,
    /// A background colour for every machine you ssh into.
    pub ssh_tint: bool,
    pub font: Font,
    pub window: Window,
    pub shell: Shell,
    pub ask: Ask,
    pub colors: ColorOverrides,
    /// Backgrounds by host name or folder.
    pub tints: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: "kubbur".into(),
            scrollback: 10_000,
            restore: true,
            option_as_alt: "none".into(),
            notify_after: 10,
            word_of_the_day: true,
            ssh_tint: true,
            font: Font::default(),
            window: Window::default(),
            shell: Shell::default(),
            ask: Ask::default(),
            colors: ColorOverrides::default(),
            tints: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    pub family: String,
    pub size: f32,
}

impl Default for Font {
    fn default() -> Self {
        // Comes with the app, see scripts/bundle.sh. Without it the Mac gives us Menlo.
        Self { family: "JetBrains Mono".into(), size: 13.0 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub columns: u16,
    pub rows: u16,
    pub padding: u16,
}

impl Default for Window {
    fn default() -> Self {
        Self { columns: 110, rows: 32, padding: 10 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shell {
    /// Empty means the login shell.
    pub program: String,
    pub args: Vec<String>,
    pub integration: bool,
    pub suggestions: bool,
    /// Carry the integration into ssh sessions.
    pub ssh: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Self { program: String::new(), args: vec![], integration: true, suggestions: true, ssh: true }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ask {
    /// Reads the question on stdin, prints a command. Empty turns the feature off.
    pub command: Vec<String>,
}

impl Default for Ask {
    fn default() -> Self {
        let command = [
            "claude", "-p", "--model", "haiku", "--tools", "", "--strict-mcp-config",
            "--setting-sources", "", "--no-session-persistence",
        ];
        Self { command: command.map(String::from).to_vec() }
    }
}

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColorOverrides {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub cursor: Option<String>,
    pub selection: Option<String>,
    pub accent: Option<String>,
    /// The 16 ANSI colours, in order.
    pub ansi: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    pub accent: Rgb,
    pub ansi: [Rgb; 16],
    pub tints: Tints,
}

const fn hex(v: u32) -> Rgb {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

const fn theme(base: [u32; 5], ansi: [u32; 16]) -> Theme {
    let mut out = [[0; 3]; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = hex(ansi[i]);
        i += 1;
    }
    Theme {
        background: hex(base[0]),
        foreground: hex(base[1]),
        cursor: hex(base[2]),
        selection: hex(base[3]),
        accent: hex(base[4]),
        ansi: out,
        tints: Tints { hosts: true, listed: Vec::new() },
    }
}

pub const THEMES: [(&str, Theme); 4] = [
    ("kubbur", theme(
        [0x15181c, 0xd5d9de, 0xe8b45a, 0x33404d, 0x5fa8d3],
        [0x23282e, 0xe06c66, 0x8fbf7a, 0xe0b265, 0x6aa5d8, 0xb48ad0, 0x62b8b4, 0xc5cad1,
         0x66707b, 0xf08a84, 0xa9d695, 0xf0c981, 0x8abfec, 0xcba6e3, 0x82d1cd, 0xf0f2f5],
    )),
    ("light", theme(
        [0xfbfaf8, 0x2b2f36, 0xb3541e, 0xd5e3f0, 0x2a6f9e],
        [0x2b2f36, 0xb93a34, 0x3f7d2c, 0x946200, 0x2a63a8, 0x8242a0, 0x1c7a78, 0x8b929b,
         0x7a828c, 0xcf4b44, 0x4c9336, 0xa87408, 0x3777c4, 0x9a55ba, 0x258f8c, 0x5a616a],
    )),
    ("tokyo-night", theme(
        [0x1a1b26, 0xc0caf5, 0xc0caf5, 0x33467c, 0x7aa2f7],
        [0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
         0x565f89, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5],
    )),
    ("gruvbox-dark", theme(
        [0x282828, 0xebdbb2, 0xebdbb2, 0x504945, 0xfabd2f],
        [0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
         0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2],
    )),
];

fn parse_hex(s: &str) -> Result<Rgb, String> {
    let digits = s.strip_prefix('#').unwrap_or(s);
    match u32::from_str_radix(digits, 16) {
        Ok(v) if digits.len() == 6 => Ok(hex(v)),
        _ => Err(format!("\"{s}\" is not a colour like \"#1a2b3c\"")),
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text).map_err(|e| {
            let line = e.span().map(|s| text[..s.start].matches('\n').count() + 1);
            match line {
                Some(line) => format!("line {line}: {}", e.message()),
                None => e.message().to_string(),
            }
        })?;
        config.theme()?;
        if !(4.0..=100.0).contains(&config.font.size) {
            return Err("font.size must be between 4 and 100".into());
        }
        // The first shell starts at this size before the window exists.
        if config.window.columns > 1000 || config.window.rows > 1000 {
            return Err("window.columns and window.rows must be at most 1000".into());
        }
        if !["none", "left", "right", "both"].contains(&config.option_as_alt.as_str()) {
            return Err("option_as_alt must be none, left, right or both".into());
        }
        Ok(config)
    }

    /// Falls back to defaults, returning a message to show, when the file is broken.
    pub fn load() -> (Self, Option<String>) {
        match std::fs::read_to_string(config_path()) {
            Ok(text) => match Self::parse(&text) {
                Ok(config) => (config, None),
                Err(e) => (Self::default(), Some(format!("config.toml: {e}"))),
            },
            Err(_) => (Self::default(), None),
        }
    }

    pub fn theme(&self) -> Result<Theme, String> {
        let mut theme = THEMES
            .iter()
            .find(|(name, _)| *name == self.theme)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| {
                let names: Vec<_> = THEMES.iter().map(|(n, _)| *n).collect();
                format!("unknown theme \"{}\" (have: {})", self.theme, names.join(", "))
            })?;
        let c = &self.colors;
        for (value, slot) in [
            (&c.background, &mut theme.background),
            (&c.foreground, &mut theme.foreground),
            (&c.cursor, &mut theme.cursor),
            (&c.selection, &mut theme.selection),
            (&c.accent, &mut theme.accent),
        ] {
            if let Some(v) = value {
                *slot = parse_hex(v)?;
            }
        }
        if let Some(ansi) = &c.ansi {
            if ansi.len() != 16 {
                return Err("colors.ansi needs exactly 16 colours".into());
            }
            for (slot, v) in theme.ansi.iter_mut().zip(ansi) {
                *slot = parse_hex(v)?;
            }
        }
        theme.tints.hosts = self.ssh_tint;
        for (place, colour) in &self.tints {
            theme.tints.listed.push((expand_home(place).to_string_lossy().into_owned(), parse_hex(colour)?));
        }
        Ok(theme)
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("kubbur")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Write the example config to `path` unless something is there already. The folder is made
/// if needed. `create_new` fails on an existing file, so a file is never overwritten.
pub fn create_config_at(path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(EXAMPLE.as_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Make sure the config file exists and can be read, and say where it is.
pub fn prepare_config() -> Result<PathBuf, String> {
    let path = config_path();
    create_config_at(&path).map_err(|e| format!("Could not create {}: {e}", path.display()))?;
    std::fs::File::open(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    Ok(path)
}

pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(config_path()).ok()?.modified().ok()
}

/// Where the bundled zsh files are unpacked.
pub fn data_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/kubbur")
    } else {
        home().join(".local/share/kubbur")
    }
}

// --- launch configs --------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    #[serde(rename = "window")]
    pub windows: Vec<LaunchWindow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LaunchWindow {
    #[serde(rename = "tab")]
    pub tabs: Vec<LaunchTab>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct LaunchTab {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub run: Vec<String>,
}

fn launch_dir() -> PathBuf {
    config_dir().join("launch")
}

pub fn launch_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(launch_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
        .collect();
    names.sort();
    names
}

/// Host names from `Host` lines of ~/.ssh/config, in file order. Read each time, since it is
/// only used when the list opens. A missing or unreadable file is no hosts.
pub fn ssh_hosts() -> Vec<String> {
    let text = std::fs::read(home().join(".ssh/config")).unwrap_or_default();
    parse_ssh_hosts(&String::from_utf8_lossy(&text))
}

/// Plain names only: no patterns, and nothing a shell would treat as more than one word, since
/// the name is typed into one. Include and Match are not followed.
fn parse_ssh_hosts(text: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        // The keyword ends at white space or "=", and does not care about case.
        let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
        if !line[..end].eq_ignore_ascii_case("host") {
            continue;
        }
        let rest = line[end..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest);
        for name in ssh_words(rest) {
            let safe = name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
            if safe && !hosts.contains(&name) {
                hosts.push(name);
            }
        }
    }
    hosts
}

/// Words of a config line: split on white space, quotes group, an unquoted `#` starts a comment.
fn ssh_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    // Inside a word, which is there even when empty if it was quoted.
    let mut started = false;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '"' || c == '\'' => (quote, started) = (Some(c), true),
            None if c == '#' && !started => break,
            None if c.is_whitespace() => {
                if std::mem::take(&mut started) {
                    words.push(std::mem::take(&mut word));
                }
            },
            None => {
                word.push(c);
                started = true;
            },
        }
    }
    if started {
        words.push(word);
    }
    words
}

pub fn load_launch(name: &str) -> Result<Launch, String> {
    let path = launch_dir().join(format!("{name}.toml"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let launch: Launch = toml::from_str(&text).map_err(|e| format!("{name}.toml: {}", e.message()))?;
    if launch.windows.iter().all(|w| w.tabs.is_empty()) {
        return Err(format!("{name}.toml has no tabs"));
    }
    Ok(launch)
}

pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home(),
        Some(rest) if rest.starts_with('/') => home().join(&rest[1..]),
        _ => Path::new(path).to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_is_valid_and_matches_defaults() {
        let example = Config::parse(EXAMPLE).unwrap();
        assert_eq!(format!("{example:?}"), format!("{:?}", Config::default()));
    }

    #[test]
    fn config_file_is_created_but_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("kubbur-config-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("kubbur/config.toml");
        // Neither the folder nor the file exists yet.
        create_config_at(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), EXAMPLE);
        // The user's own file stays as it is.
        std::fs::write(&path, "[font]\nsize = 20\n").unwrap();
        create_config_at(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[font]\nsize = 20\n");
        // An empty file is theirs too.
        std::fs::write(&path, "").unwrap();
        create_config_at(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        // Something that is not a folder in the way is an error, not a panic.
        assert!(create_config_at(&path.join("x/config.toml")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_config_is_valid() {
        Config::parse("").unwrap();
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(Config::parse("\n[font]\nsiz = 3").unwrap_err().starts_with("line 3"));
        assert!(Config::parse("theme = \"nope\"").unwrap_err().contains("tokyo-night"));
        assert!(Config::parse("[colors]\ncursor = \"red\"").unwrap_err().contains("red"));
    }

    #[test]
    fn ssh_hosts_are_plain_names_from_host_lines() {
        let text = "# Host commented\n\
            Host pi\n  HostName 10.0.0.2\n\
            host=nas  backup # not-a-host\n\
            HOST = \"quoted\" 'single' \"two words\"\n\
            \tHost *.example.com web? !not gate-way\n\
            Host pi again_1 -oProxyCommand=x a;b a$b ~x $(x) þór\n\
            Hostname notahost\n\
            Host\n\
            Match host zed\n";
        let hosts = parse_ssh_hosts(text);
        assert_eq!(hosts, ["pi", "nas", "backup", "quoted", "single", "gate-way", "again_1"]);
        assert!(parse_ssh_hosts("").is_empty());
    }

    // The first shell is started at this size before the window exists, and a terminal of
    // 65535 x 65535 cells wants 100 GB: the process dies at start-up, every time.
    #[test]
    fn a_window_too_big_to_allocate_is_a_mistake() {
        assert!(Config::parse("[window]\ncolumns = 65535\nrows = 65535").is_err());
        assert!(Config::parse("[window]\ncolumns = 300\nrows = 100").is_ok());
        assert!(Config::parse("[window]\ncolumns = 0\nrows = 0").is_ok());
    }

    #[test]
    fn damaged_ssh_config_gives_plain_names() {
        use crate::session::fuzz::{Rng, damage};
        let base = "Host pi\n  HostName x\nhost=nas  backup # c\nHOST = \"quoted\" 'single' \"two words\"\n\tHost *.e.com web? !no gate-way\n";
        for seed in 0..300 {
            let mut rng = Rng(seed + 1);
            for host in parse_ssh_hosts(&damage(&mut rng, base)) {
                assert!(!host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)), "{host:?}");
            }
        }
    }

    #[test]
    fn example_launch_config_parses() {
        let launch: Launch = toml::from_str(include_str!("../examples/launch/work.toml")).unwrap();
        assert_eq!(launch.windows.len(), 2);
        assert_eq!(launch.windows[0].tabs.len(), 2);
    }
}
