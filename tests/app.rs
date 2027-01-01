//! The app itself, with a keyboard and a mouse, in a display that nobody sees. What comes of it is
//! read from files that the shell writes, the clipboard, titles, saved tabs and pixels.
//!
//! Needs what is in the Dockerfile: Xvfb, openbox, xdotool, xclip and ImageMagick.
//!
//!   cargo test --test app
//!   KUBBUR_APP_STEPS=5000 KUBBUR_APP_SEED=7 cargo test --test app anything
#![cfg(target_os = "linux")]

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const COLUMNS: i32 = 80;
const ROWS: i32 = 24;
const PADDING: i32 = 10;
const SCREEN: (i32, i32) = (1280, 960);

/// What the tests have in their config unless they say otherwise. No suggestions, as most of these
/// type the same things again.
const CONFIG: &str = "word_of_the_day = false\n[window]\ncolumns = 80\nrows = 24\npadding = 10\n[shell]\nsuggestions = false\n";

const MANAGER: &str = "<openbox_config xmlns='http://openbox.org/3.4/rc'><theme><keepBorder>no</keepBorder></theme><applications><application class='*'><decor>no</decor></application></applications></openbox_config>";

/// So many at a time: each has a display and an app.
static FREE: (Mutex<usize>, Condvar) = (Mutex::new(2), Condvar::new());

struct App {
    home: PathBuf,
    display: String,
    servers: Vec<Child>,
    app: Option<Child>,
    opened: Instant,
    asked: Cell<usize>,
    /// What the clock on the wall goes by.
    zone: &'static str,
}

fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

impl App {
    /// A display and a home folder, with nothing in them yet.
    fn prepare(name: &str) -> Self {
        let mut free = FREE.0.lock().unwrap();
        while *free == 0 {
            free = FREE.1.wait(free).unwrap();
        }
        *free -= 1;
        drop(free);

        let home = std::env::temp_dir().join(format!("kubbur-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // Without the folder for its data it would welcome you.
        for dir in [".config/kubbur/launch", ".local/share/kubbur", "bin", ".ssh"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let mut app = Self { home, display: String::new(), servers: Vec::new(), app: None, opened: Instant::now(), asked: Cell::new(0), zone: "UTC" };
        app.write(".zshrc", "PS1='%% '; path=(~/bin $path); : > ~/ready.$$; unsetopt beep\n");
        app.write(".config/kubbur/config.toml", CONFIG);

        let size = format!("{}x{}x24", SCREEN.0, SCREEN.1);
        let mut server = Command::new("Xvfb");
        server.args(["-displayfd", "1", "-screen", "0", &size, "-nolisten", "tcp"]).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut server = server.spawn().expect("Xvfb is in the container, see the Dockerfile");
        let mut number = String::new();
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut number).unwrap();
        app.servers.push(server);
        app.display = format!(":{}", number.trim());
        // Without title bars, which xdotool counts twice in where a window is.
        std::fs::create_dir_all(app.home.join(".config/openbox")).unwrap();
        app.write(".config/openbox/rc.xml", MANAGER);
        let manager = app.command("openbox").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        app.servers.push(manager);
        // It is there once it says which windows there are.
        wait("the window manager", || app.command("xdotool").args(["get_num_desktops"]).stderr(Stdio::null()).output().ok().filter(|out| out.status.success()));
        app
    }

    /// The app with a shell that is ready.
    fn start(name: &str) -> Self {
        let mut app = Self::prepare(name);
        app.open(&[]);
        app
    }

    fn open(&mut self, args: &[&str]) {
        self.launch(args);
        self.shells(1);
    }

    fn launch(&mut self, args: &[&str]) {
        for file in self.files("ready.") {
            std::fs::remove_file(file).unwrap();
        }
        let log = std::fs::File::options().create(true).append(true).open(self.home.join("log")).unwrap();
        let app = self.command(env!("CARGO_BIN_EXE_kubbur")).args(args).stdout(Stdio::null()).stderr(log).spawn().unwrap();
        (self.app, self.opened) = (Some(app), Instant::now());
        wait("a window", || self.active());
    }

    /// Waits until so many shells have read their startup files since the app was opened.
    fn shells(&self, count: usize) {
        wait(&format!("{count} shells"), || (self.files("ready.").len() >= count).then_some(()));
        pause(150);
    }

    fn files(&self, start: &str) -> Vec<PathBuf> {
        let files = std::fs::read_dir(&self.home).unwrap().flatten().map(|entry| entry.path());
        files.filter(|path| path.file_name().unwrap().to_string_lossy().starts_with(start)).collect()
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        let path = format!("{}/bin:{}", self.home.display(), std::env::var("PATH").unwrap());
        command.env("DISPLAY", &self.display).env("HOME", &self.home).env("SHELL", "/bin/zsh").env("PATH", path).env("TZ", self.zone).current_dir(&self.home);
        for name in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "ZDOTDIR", "KUBBUR_ZDOTDIR"] {
            command.env_remove(name);
        }
        command
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.home.join(name), text).unwrap();
    }

    fn script(&self, name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.home.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.home.join(name)).unwrap_or_default()
    }

    /// Waits for a file with something in it.
    fn written(&self, name: &str) -> String {
        wait(name, || Some(self.read(name)).filter(|text| text.ends_with('\n'))).trim_end().to_string()
    }

    fn xdotool(&self, args: &[&str]) -> String {
        let out = self.command("xdotool").args(args).stderr(Stdio::null()).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    // --- keyboard ----------------------------------------------------------

    fn keys(&self, text: &str) {
        self.xdotool(&["type", "--delay", "4", "--", text]);
    }

    fn key(&self, names: &str) {
        for name in names.split(' ') {
            // One that is not on the keyboard is put there for as long as this takes.
            let slow = ["thorn", "eacute", "udiaeresis", "EuroSign"].contains(&name);
            self.xdotool(&["key", "--delay", if slow { "150" } else { "4" }, name]);
        }
        pause(40);
    }

    fn run(&self, line: &str) {
        self.keys(line);
        self.key("Return");
    }

    /// Runs something in the shell and gives what it printed.
    fn ask(&self, line: &str) -> String {
        let n = self.asked.replace(self.asked.get() + 1);
        self.run(&format!("{{ {line} }} > ~/o{n}; echo > ~/d{n}"));
        self.written(&format!("d{n}"));
        self.read(&format!("o{n}")).trim_end().to_string()
    }

    /// What programs are sent for these keys, as `cat -v` writes it.
    fn sent(&self, press: impl FnOnce()) -> String {
        self.sent_after("", press)
    }

    /// The same after they have printed something.
    fn sent_after(&self, print: &str, press: impl FnOnce()) -> String {
        let n = self.asked.replace(self.asked.get() + 1);
        self.run(&format!("stty -icanon -echo -isig -icrnl; printf '{print}'; sh -c 'echo $$ > ~/s{n}; exec cat -v > ~/o{n}'"));
        let cat = self.written(&format!("s{n}"));
        pause(200);
        press();
        // Until no more comes.
        let mut last = None;
        while last != Some(self.read(&format!("o{n}"))) {
            last = Some(self.read(&format!("o{n}")));
            pause(300);
        }
        // Reading goes key by key, so it is ended from outside.
        let _ = Command::new("kill").arg(cat).status();
        pause(100);
        self.run("stty sane");
        self.read(&format!("o{n}"))
    }

    // --- mouse -------------------------------------------------------------

    /// The size and place of the window in front.
    fn place(&self) -> [i32; 4] {
        let text = self.xdotool(&["getactivewindow", "getwindowgeometry", "--shell"]);
        let value = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.parse().ok()).unwrap_or_else(|| panic!("no {name} in {text:?}"));
        ["X=", "Y=", "WIDTH=", "HEIGHT="].map(value)
    }

    /// A point in a cell, so many quarters from its left, for a window of the size in `CONFIG`.
    fn cell(&self, column: i32, row: i32, quarters: i32) -> (i32, i32) {
        let [x, y, width, height] = self.place();
        let (w, h) = ((width - 2 * PADDING) / COLUMNS, (height - 2 * PADDING) / ROWS);
        (x + PADDING + column * w + w * quarters / 4, y + PADDING + row * h + h / 2)
    }

    fn point(&self, column: i32, row: i32) {
        self.point_at(column, row, 1);
    }

    fn point_at(&self, column: i32, row: i32, quarters: i32) {
        let (x, y) = self.cell(column, row, quarters);
        self.xdotool(&["mousemove", "--sync", &x.to_string(), &y.to_string()]);
        pause(20);
    }

    fn click(&self, column: i32, row: i32, times: usize) {
        self.point(column, row);
        self.xdotool(&["click", "--repeat", &times.to_string(), "--delay", "40", "1"]);
        // Long enough not to be taken together with the next one.
        pause(450);
    }

    /// From one cell to another, with all of both.
    fn drag(&self, from: (i32, i32), to: (i32, i32)) {
        let (start, end) = if (from.1, from.0) < (to.1, to.0) { (1, 3) } else { (3, 1) };
        self.point_at(from.0, from.1, start);
        self.xdotool(&["mousedown", "1"]);
        self.point((from.0 + to.0) / 2, to.1);
        self.point_at(to.0, to.1, end);
        self.xdotool(&["mouseup", "1"]);
        pause(60);
    }

    /// The text that can be seen, by selecting all of it.
    fn seen(&self) -> String {
        self.drag((0, 0), (COLUMNS - 1, ROWS - 1));
        self.copied("super+c").trim_end().to_string()
    }

    // --- clipboard ---------------------------------------------------------

    /// What these keys put on the clipboard. A debug build may be drawing for a while first.
    fn copied(&self, keys: &str) -> String {
        const NOTHING: &str = "nothing was copied";
        self.copy(NOTHING);
        self.key(keys);
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            let text = self.clipboard();
            if text != NOTHING || Instant::now() > deadline {
                return text;
            }
            pause(30);
        }
    }

    fn clipboard(&self) -> String {
        let out = self.command("timeout").args(["3", "xclip", "-o", "-selection", "clipboard"]).stderr(Stdio::null()).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    fn copy(&self, text: &str) {
        let mut xclip = self.command("xclip").args(["-i", "-selection", "clipboard"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        xclip.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        // It stays behind to hand the text out.
        xclip.wait().unwrap();
    }

    // --- windows -----------------------------------------------------------

    fn active(&self) -> Option<String> {
        Some(self.xdotool(&["getactivewindow"])).filter(|id| !id.is_empty())
    }

    fn title(&self) -> String {
        // Around what is not Latin it says which alphabet that is.
        self.xdotool(&["getactivewindow", "getwindowname"]).replace("\x1b%G", "").replace("\x1b%@", "")
    }

    fn titled(&self, title: &str) {
        let mut last = String::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while last != title {
            assert!(Instant::now() < deadline, "the title is {last:?}, not {title:?}");
            pause(20);
            last = self.title();
        }
    }

    /// The saved tabs: the folder of each.
    fn saved(&self) -> Vec<String> {
        let text = self.read(".local/share/kubbur/session.toml");
        text.lines().filter_map(|line| Some(line.strip_prefix("dir = \"")?.strip_suffix('"')?.to_string())).collect()
    }

    fn running(&mut self) -> bool {
        self.app.as_mut().unwrap().try_wait().unwrap().is_none()
    }

    /// Waits until it ends by itself, which has to be without complaints.
    fn ends(&mut self) {
        let status = wait("the end of the app", || self.app.as_mut().unwrap().try_wait().unwrap());
        assert!(status.success(), "{status}: {}", self.read("log"));
        self.app = None;
        assert_eq!(self.read("log"), "");
    }

    /// Leaves the shell, and with it the app. One that ends at once would be taken for broken.
    fn leave(&mut self) {
        std::thread::sleep(Duration::from_millis(2100).saturating_sub(self.opened.elapsed()));
        self.run("exit");
        self.ends();
    }

    // --- pixels ------------------------------------------------------------

    fn picture(&self) -> Picture {
        pause(120);
        let out = self.command("import").args(["-window", "root", "-depth", "8", "rgb:-"]).output().unwrap();
        assert_eq!(out.stdout.len() as i32, SCREEN.0 * SCREEN.1 * 3, "{}", String::from_utf8_lossy(&out.stderr));
        let [x, y, width, height] = self.place();
        Picture { bytes: out.stdout, x, y, width, height }
    }

    /// The background of the window in front, in the corner where nothing is ever written.
    fn background(&self) -> [u8; 3] {
        let picture = self.picture();
        picture.at(picture.width - 3, 3)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the app said: {:?}", self.read("log"));
            let name = self.home.file_name().unwrap().to_string_lossy();
            let keep = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("dist/failed-{}.png", name.rsplit_once(&format!("{}-", std::process::id())).unwrap().1));
            let _ = std::fs::create_dir_all(keep.parent().unwrap());
            let _ = self.command("import").args(["-window", "root"]).arg(&keep).status();
            eprintln!("how it looked: {}", keep.display());
        }
        for child in self.app.iter_mut().chain(self.servers.iter_mut().rev()) {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.home);
        *FREE.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        FREE.1.notify_one();
    }
}

struct Picture {
    bytes: Vec<u8>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Picture {
    /// Of the window, not the screen.
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let at = (((self.y + y) * SCREEN.0 + self.x + x) * 3) as usize;
        self.bytes[at..at + 3].try_into().unwrap()
    }

    /// How many pixels of a cell have exactly this colour, and how many there are.
    fn count(&self, column: i32, row: i32, colour: [u8; 3]) -> (i32, i32) {
        let (w, h) = ((self.width - 2 * PADDING) / COLUMNS, (self.height - 2 * PADDING) / ROWS);
        let (x, y) = (PADDING + column * w, PADDING + row * h);
        let same = (0..w * h).filter(|n| self.at(x + n % w, y + n / w) == colour).count();
        (same as i32, w * h)
    }

    fn full(&self, column: i32, row: i32, colour: [u8; 3]) -> bool {
        let (same, all) = self.count(column, row, colour);
        same == all
    }
}

const GROUND: [u8; 3] = [0x15, 0x18, 0x1c];
const LIGHT: [u8; 3] = [0xfb, 0xfa, 0xf8];

// --- keyboard ----------------------------------------------------------------

#[test]
fn what_is_typed_reaches_the_shell() {
    let mut app = App::start("typing");
    assert_eq!(app.ask("echo 'Hello, World! #1 $HOME ~ | & <> {}[] \\ %^*';"), "Hello, World! #1 $HOME ~ | & <> {}[] \\ %^*");
    // Editing in the line: back, in between, and to its ends with Cmd.
    app.keys("ho X > ~/line");
    app.key("super+Left");
    app.keys("ec");
    app.key("super+Right BackSpace");
    app.keys("es");
    app.key("Left Left Left Left Left Left Left Left Left Left BackSpace");
    app.keys("edited");
    app.key("Return");
    assert_eq!(app.written("lines"), "edited");
    // Cmd+Backspace takes the line away.
    app.keys("echo wrong > ~/wrong");
    app.key("super+BackSpace");
    assert_eq!(app.ask("echo right;"), "right");
    assert_eq!(app.read("wrong"), "");
    app.leave();
}

#[test]
fn programs_get_the_keys_that_were_pressed() {
    let app = App::start("keys");
    let sent = app.sent(|| app.key("Up Down ctrl+Right shift+F5 F1 Home Delete alt+b ctrl+a shift+Tab Prior alt+Left Escape"));
    assert_eq!(sent, "^[[A^[[B^[[1;5C^[[15;2~^[OP^[[H^[[3~^[b^A^[[Z^[[5~^[b^[");
    // Arrows as full-screen programs ask for them.
    let sent = app.sent_after("\\e[?1h", || app.key("Up ctrl+Up End"));
    assert_eq!(sent, "^[OA^[[1;5A^[OF");
    // What Kubbur has for itself is not sent, nor are keys with Cmd that mean nothing.
    let sent = app.sent(|| app.key("super+j super+x super+Up super+Down x"));
    assert_eq!(sent, "x");
}

#[test]
fn letters_of_other_languages_come_from_the_keyboard_and_the_clipboard() {
    let app = App::start("letters");
    app.keys("echo ");
    app.key("thorn eacute udiaeresis EuroSign");
    app.run(" > ~/letters");
    assert_eq!(app.written("letters"), "þéü€");
    app.copy("echo 'það 日本 🦀' > ~/pasted");
    app.key("super+v Return");
    assert_eq!(app.written("pasted"), "það 日本 🦀");
}

// --- clipboard and blocks ------------------------------------------------------

#[test]
fn a_paste_is_not_run_by_itself() {
    let app = App::start("paste");
    app.copy("echo one > ~/one\necho two > ~/two\n");
    app.key("super+v");
    pause(300);
    assert_eq!(app.read("one"), "");
    app.key("Return");
    assert_eq!((app.written("one"), app.written("two")), ("one".into(), "two".into()));
}

#[test]
fn blocks_are_picked_copied_and_put_on_the_prompt() {
    let mut app = App::start("blocks");
    app.run("echo first; echo more");
    app.run("echo second");
    app.run("echo >> ~/times; wc -l < ~/times");
    app.written("times");
    app.key("super+Up");
    assert_eq!(app.copied("super+c"), "echo >> ~/times; wc -l < ~/times\n1");
    // On up with the arrow alone, and back.
    app.key("Up");
    assert_eq!(app.copied("super+c"), "echo second\nsecond");
    app.key("super+Up");
    assert_eq!(app.copied("super+c"), "echo first; echo more\nfirst\nmore");
    assert_eq!(app.copied("super+shift+c"), "echo first; echo more");
    // There is none above it.
    app.key("super+Up");
    assert_eq!(app.copied("super+shift+c"), "echo first; echo more");
    app.key("Down Down");
    assert_eq!(app.copied("super+shift+c"), "echo >> ~/times; wc -l < ~/times");
    // On the prompt, but not run until Return.
    app.key("super+Return");
    pause(300);
    assert_eq!(app.read("times"), "\n");
    app.key("Return");
    wait("the second time", || (app.read("times") == "\n\n").then_some(()));
    // Escape lets go: then there is nothing to copy.
    app.key("super+Up Escape");
    assert_eq!(app.copied("super+c"), "nothing was copied");
    // And the arrow is the shell's again.
    app.key("Up Up Up Return");
    pause(200);
    app.key("super+Up");
    assert_eq!(app.copied("super+c"), "echo second\nsecond");
    app.key("Escape");
    app.leave();
}

#[test]
fn clearing_leaves_only_the_prompt() {
    let app = App::start("clear");
    app.run("seq 1 100");
    app.ask("true;");
    app.key("super+k");
    pause(200);
    assert_eq!(app.seen(), "%");
    // Nothing is left to scroll to.
    app.key("super+Home");
    assert_eq!(app.seen(), "%");
    app.click(40, 10, 1);
    assert_eq!(app.ask("echo works;"), "works");
}

#[test]
fn programs_can_copy_but_not_look() {
    let app = App::start("osc52");
    app.copy("secret");
    app.run("printf '\\e]52;c;Y29waWVkIMO+\\a'");
    wait("the clipboard", || (app.clipboard() == "copied þ").then_some(()));
    // What is asked for is never told.
    app.copy("secret");
    let sent = app.sent(|| {});
    assert_eq!(sent, "");
    app.run("printf '\\e]52;c;?\\a'; read -t 1 -k 5 x; echo \"<$x>\" > ~/told");
    assert!(!app.written("told").contains("52"), "{}", app.read("told"));
}

// --- mouse -------------------------------------------------------------------

#[test]
fn text_is_selected_with_the_mouse() {
    let app = App::start("select");
    app.run("clear; echo one two/three four; echo 'second line'");
    pause(300);
    // Row 0 has the first, row 1 the second.
    app.drag((4, 0), (6, 0));
    assert_eq!(app.copied("super+c"), "two");
    app.drag((8, 1), (4, 0));
    assert_eq!(app.copied("super+c"), "two/three four\nsecond li");
    app.click(5, 0, 2);
    assert_eq!(app.copied("super+c"), "two/three");
    app.click(1, 1, 3);
    assert_eq!(app.copied("super+c").trim_end(), "second line");
    // Typing lets go of it.
    app.keys("x");
    assert_eq!(app.copied("super+c"), "nothing was copied");
}

#[test]
fn a_click_moves_the_cursor_or_picks_a_block() {
    let app = App::start("click");
    app.run("clear");
    pause(200);
    app.keys("echo abcdef > ~/clicked");
    // "% echo " is seven wide.
    app.click(9, 0, 1);
    app.keys("X");
    app.click(8, 0, 1);
    app.keys("Y");
    app.key("Return");
    assert_eq!(app.written("clicked"), "aYbXcdef");
    app.run("echo out; echo put");
    pause(200);
    app.click(1, 2, 1);
    assert_eq!(app.copied("super+c"), "echo out; echo put\nout\nput");
    // Once more lets go.
    app.click(1, 2, 1);
    assert_eq!(app.copied("super+c"), "nothing was copied");
}

#[test]
fn the_wheel_and_keys_scroll() {
    let app = App::start("wheel");
    app.run("clear; seq 1000 1200");
    app.ask("true;");
    let first = |app: &App| app.seen().lines().next().unwrap_or_default().to_string();
    let bottom: i32 = first(&app).parse().unwrap();
    app.point(20, 10);
    app.xdotool(&["click", "--repeat", "5", "4"]);
    // Three lines each.
    assert_eq!(first(&app), (bottom - 15).to_string());
    app.point(20, 10);
    app.xdotool(&["click", "--repeat", "2", "5"]);
    assert_eq!(first(&app), (bottom - 9).to_string());
    app.key("shift+Prior");
    assert_eq!(first(&app), (bottom - 9 - ROWS).to_string());
    app.key("super+Home");
    assert!(app.seen().contains("1000\n1001"));
    app.key("super+End");
    assert_eq!(first(&app), bottom.to_string());
    // Typing goes back to the end.
    app.key("super+Home");
    app.keys("x");
    pause(100);
    assert!(app.seen().ends_with("% x"));
}

#[test]
fn programs_get_the_mouse_when_they_ask() {
    let app = App::start("reports");
    app.run("clear; printf '\\e[?1000h\\e[?1006h'");
    let sent = app.sent(|| {
        app.click(4, 2, 1);
        app.point(9, 9);
        app.xdotool(&["click", "3"]);
        app.xdotool(&["click", "4"]);
    });
    assert_eq!(sent, "^[[<0;5;3M^[[<0;5;3m^[[<2;10;10M^[[<2;10;10m".to_string() + &"^[[<64;10;10M".repeat(3));
    // Movement too, with a button held or without, once for each cell.
    app.run("printf '\\e[?1000l\\e[?1003h'");
    let sent = app.sent(|| {
        app.point(1, 1);
        app.drag((3, 3), (5, 3));
    });
    assert!(sent.contains("^[[<35;2;2M^[[<35;4;4M^[[<0;4;4M^[[<32;5;4M^[[<32;6;4M^[[<0;6;4m"), "{sent}");
    // With Shift the mouse is yours.
    app.run("clear; echo word");
    pause(200);
    app.point(1, 0);
    app.xdotool(&["keydown", "shift"]);
    app.xdotool(&["click", "--repeat", "2", "--delay", "40", "1"]);
    app.xdotool(&["keyup", "shift"]);
    assert_eq!(app.copied("super+c"), "word");
}

#[test]
fn in_full_screen_programs_the_wheel_is_the_arrows() {
    let app = App::start("alternate");
    app.run("printf '\\e[?1049h'");
    let sent = app.sent(|| {
        app.point(5, 5);
        app.xdotool(&["click", "4"]);
        app.xdotool(&["click", "5"]);
    });
    assert_eq!(sent, "^[[A^[[A^[[A^[[B^[[B^[[B");
    app.run("printf '\\e[?1049l'");
    assert_eq!(app.ask("echo back;"), "back");
}

#[test]
fn links_and_the_config_are_opened() {
    let app = App::start("links");
    app.script("xdg-open", "echo \"$1\" >> ~/opened");
    std::fs::remove_file(app.home.join(".config/kubbur/config.toml")).unwrap();
    app.run("clear; echo see https://a.is/x, or; printf '\\e]8;;https://b.is\\ahere\\e]8;;\\a\\n'");
    pause(300);
    let with_cmd = |column, row| {
        app.point(column, row);
        app.xdotool(&["keydown", "super"]);
        app.xdotool(&["click", "1"]);
        app.xdotool(&["keyup", "super"]);
        pause(200);
    };
    with_cmd(1, 0);
    with_cmd(10, 0);
    with_cmd(2, 1);
    wait("both links", || (app.read("opened") == "https://a.is/x\nhttps://b.is\n").then_some(()));
    app.key("super+comma");
    let path = app.home.join(".config/kubbur/config.toml");
    wait("the config", || app.read("opened").ends_with(&format!("{}\n", path.display())).then_some(()));
    assert_eq!(app.read(".config/kubbur/config.toml"), include_str!("../examples/config.toml"));
}

#[test]
fn a_link_is_shown_for_as_long_as_cmd_is_held() {
    let app = App::start("hover");
    app.run("clear; echo https://a.is/x; echo");
    app.point(3, 0);
    // It is in a bar at the bottom.
    let shown = || {
        pause(200);
        !app.picture().full(COLUMNS - 1, ROWS - 1, GROUND)
    };
    assert!(!shown());
    app.xdotool(&["keydown", "super"]);
    assert!(shown());
    app.xdotool(&["keyup", "super"]);
    assert!(!shown(), "after Cmd was let go");
}

#[test]
fn a_long_link_is_cut_off_where_the_text_ends() {
    let app = App::start("long");
    app.run("clear; printf 'https://a.is/%0200d\\n' 0");
    app.point(3, 0);
    app.xdotool(&["keydown", "super"]);
    pause(200);
    let picture = app.picture();
    app.xdotool(&["keyup", "super"]);
    assert!(!picture.full(COLUMNS - 1, ROWS - 1, GROUND));
    // Nothing is in the margin but the bar itself.
    for y in picture.height - 40..picture.height - 1 {
        for x in picture.width - PADDING + 1..picture.width - 1 {
            assert_eq!(picture.at(x, y), picture.at(picture.width - PADDING / 2, y), "{x}, {y}");
        }
    }
}

#[test]
fn the_word_is_that_of_the_day_where_you_are() {
    let words = include_str!("../src/words.txt");
    let word = |ahead: i64| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let day = (now + ahead * 3600) / 86_400;
        words.lines().nth(day as usize % words.lines().count()).unwrap().split('\t').next().unwrap()
    };
    // So far apart that it is never the same day in both. The sign is the other way round in TZ.
    for (name, zone, ahead) in [("east", "XXX-14", 14), ("west", "XXX12", -12)] {
        let mut app = App::prepare(name);
        app.zone = zone;
        app.write(".config/kubbur/config.toml", &CONFIG.replace("word_of_the_day = false", "word_of_the_day = true"));
        let before = word(ahead);
        app.open(&[]);
        let seen = app.seen();
        // Midnight may have passed.
        assert!([before, word(ahead)].iter().any(|word| seen.starts_with(&format!("{word} · "))), "{zone}: {seen}");
    }
}

// --- search, ask and launch ------------------------------------------------------

#[test]
fn search_goes_to_what_it_finds() {
    let app = App::start("search");
    app.run("clear; for i in {1..300}; do echo line $i.; done");
    app.ask("true;");
    assert!(!app.seen().contains("line 50."));
    app.key("super+f");
    app.keys("LINE 50.");
    // A capital wants the same letters.
    assert!(!app.seen().contains("line 50."));
    app.key("super+BackSpace");
    app.keys("line 50.");
    assert!(app.seen().contains("line 50."));
    // From the newest to older ones and round to it again.
    app.key("super+BackSpace");
    app.keys("line 1.");
    assert!(app.seen().starts_with("% clear") || app.seen().starts_with("line 1."), "{}", app.seen());
    app.key("super+BackSpace");
    app.keys("0.");
    app.key("Return Return Return Return Return Return Return Return Return Return");
    assert!(app.seen().contains("line 200."), "{}", app.seen());
    app.key("shift+Return shift+Return shift+Return");
    assert!(app.seen().contains("line 230."), "{}", app.seen());
    // Nothing of it was typed into the shell.
    app.key("Escape super+End");
    assert!(app.seen().ends_with("\n%"), "{}", app.seen());
    assert_eq!(app.ask("echo fine;"), "fine");
}

#[test]
fn search_stays_where_it_is_while_more_is_printed() {
    let app = App::start("staying");
    app.run("clear; for i in {1..200}; do echo line $i.; done; (sleep 3; echo line 201.; : > ~/more) &|");
    pause(300);
    app.key("super+f");
    app.keys("line");
    // Far enough up for it to have scrolled.
    app.xdotool(&["key", "--repeat", "60", "--delay", "5", "Return"]);
    pause(300);
    let before = app.seen();
    assert_eq!(app.read("more"), "", "too slow to tell");
    assert!(before.contains("line 140.") && !before.contains("line 200."), "{before}");
    wait("more output", || app.home.join("more").exists().then_some(()));
    pause(600);
    app.key("Return shift+Return");
    assert_eq!(app.seen(), before);
}

#[test]
fn a_question_becomes_a_command_on_the_prompt() {
    let mut app = App::prepare("ask");
    app.write(".config/kubbur/config.toml", &format!("{CONFIG}[ask]\ncommand = ['~/bin/tool', 'an argument']\n"));
    app.script("tool", "sed -n 's/^Question: /echo /p' > ~/question; echo \"$1\" > ~/argument; echo '```'; cat ~/question; echo '```'");
    app.open(&[]);
    app.key("super+i");
    app.keys("list all filesX");
    app.key("BackSpace Return");
    assert_eq!((app.written("question"), app.written("argument")), ("echo list all files".into(), "an argument".into()));
    pause(400);
    app.key("Return");
    pause(200);
    app.run(" > ~/asked");
    assert_eq!(app.written("asked"), "list all files");
    // One that fails says so and leaves the prompt alone.
    app.script("tool", "echo >> ~/calls; echo no luck >&2; exit 1");
    app.key("super+i");
    app.run("x");
    app.written("calls");
    pause(300);
    app.key("Escape");
    // It closed the question, and did not get to the shell.
    assert_eq!(app.ask("echo fine;"), "fine");
    app.leave();
}

#[test]
fn the_list_opens_launch_configs_and_machines() {
    let app = App::start("list");
    app.write(".config/kubbur/launch/work.toml", "[[window]]\n[[window.tab]]\ntitle = 'api'\ndir = '/usr'\nrun = ['pwd > ~/where', 'echo second >> ~/where']\n");
    app.write(".config/kubbur/launch/other.toml", "nonsense");
    app.write(".ssh/config", "Host pi nas\n");
    app.script("ssh", "[ \"$1\" = -G ] && { echo user me; exit; }\necho \"$1 $2\" > ~/ssh; exec sleep 60");
    app.key("super+p");
    app.keys("wor");
    app.key("Return");
    wait("both commands", || (app.read("where") == "/usr\nsecond\n").then_some(()));
    app.titled("api");
    app.key("super+p");
    app.keys("s");
    // `nas` is the only one with an s in it that is not there yet.
    app.key("Return");
    assert_eq!(app.written("ssh"), "-t nas");
    app.titled("🌐 ssh nas - /usr");
    // A machine has a background of its own.
    let tint = app.background();
    assert!(tint != GROUND && tint.iter().all(|part| *part < 0x60), "{tint:?}");
}

#[test]
fn a_launch_config_opens_all_its_tabs() {
    let mut app = App::prepare("launch");
    std::fs::create_dir(app.home.join("a folder")).unwrap();
    app.write(
        ".config/kubbur/launch/two.toml",
        "[[window]]\n[[window.tab]]\ndir = '~/a folder'\nrun = ['echo \"$PWD\" > ~/one']\n[[window.tab]]\ndir = '/nope'\nrun = ['echo \"$PWD\" > ~/two']\n[[window]]\n[[window.tab]]\ntitle = 'last'\n",
    );
    app.launch(&["--launch", "two"]);
    app.shells(3);
    assert_eq!(app.written("one"), app.home.join("a folder").display().to_string());
    // One that is not there is the home folder.
    assert_eq!(app.written("two"), app.home.display().to_string());
    // It does not take the place of the tabs you had.
    assert!(app.saved().is_empty());
}

// --- windows and tabs ------------------------------------------------------------

#[test]
fn tabs_come_back_the_next_time() {
    let mut app = App::start("restore");
    std::fs::create_dir_all(app.home.join("a \"b\" þ")).unwrap();
    app.run("cd /usr/lib");
    wait("the folder", || (app.saved() == ["/usr/lib"]).then_some(()));
    // A new one is in the same folder.
    app.key("super+t");
    app.shells(2);
    wait("two tabs", || (app.saved() == ["/usr/lib", "/usr/lib"]).then_some(()));
    app.copy("cd ~/'a \"b\" þ'");
    app.key("super+v Return");
    let odd = app.home.join("a \\\"b\\\" þ").display().to_string();
    wait("the other folder", || (app.saved() == ["/usr/lib".to_string(), odd.clone()]).then_some(()));
    app.key("super+n");
    app.shells(3);
    wait("three", || (app.saved().len() == 3).then_some(()));

    // It ends without a chance to say anything, and comes back as it was.
    app.app.as_mut().unwrap().kill().unwrap();
    app.app.as_mut().unwrap().wait().unwrap();
    app.launch(&[]);
    app.shells(3);
    assert_eq!(app.saved(), ["/usr/lib".to_string(), odd.clone(), odd.clone()]);

    // A second copy leaves the tabs to the first.
    let mut other = app.command(env!("CARGO_BIN_EXE_kubbur")).stderr(Stdio::null()).spawn().unwrap();
    app.shells(4);
    assert_eq!(app.saved().len(), 3);
    other.kill().unwrap();
    other.wait().unwrap();

    // Closing them one by one, the last of which is the end of it.
    for left in [2, 1] {
        wait("a window", || app.active());
        app.key("super+w");
        wait("one less", || (app.saved().len() == left).then_some(()));
        pause(200);
    }
    app.key("super+w");
    app.ends();
    assert!(!app.home.join(".local/share/kubbur/session.toml").exists());
}

#[test]
fn a_closed_tab_can_be_opened_again() {
    let app = App::start("reopen");
    app.run("cd /usr");
    app.key("super+t");
    app.shells(2);
    app.run("cd /usr/share");
    wait("the folder", || (app.saved() == ["/usr", "/usr/share"]).then_some(()));
    app.key("super+w");
    wait("one tab", || (app.saved() == ["/usr"]).then_some(()));
    pause(200);
    app.key("super+shift+t");
    app.shells(3);
    assert_eq!(app.ask("pwd;"), "/usr/share");
    // There are no more: it says so and that is all.
    app.key("super+shift+t");
    assert_eq!(app.saved(), ["/usr", "/usr/share"]);
    assert_eq!(app.ask("echo fine;"), "fine");
}

#[test]
fn a_running_command_is_not_closed_at_once() {
    let mut app = App::start("running");
    app.run("sleep 4444");
    app.titled("⏳ sleep - ~");
    app.key("super+w");
    pause(400);
    assert!(app.running());
    // Anything else takes it back.
    app.key("x super+w");
    pause(400);
    assert!(app.running());
    app.key("super+w");
    app.ends();
    let left = Command::new("pgrep").args(["-f", "^sleep 4444"]).output().unwrap();
    assert!(left.stdout.is_empty(), "the command goes on");
}

#[test]
fn a_shell_that_cannot_start_leaves_its_window() {
    let mut app = App::prepare("broken-shell");
    app.write(".config/kubbur/config.toml", "[shell]\nprogram = '/bin/sh'\nargs = ['-c', 'echo something is wrong; exit 3']\n");
    app.launch(&[]);
    pause(1000);
    assert!(app.running());
    app.key("super+w");
    app.ends();
    // One that is not there at all is replaced by the login shell.
    app.write(".config/kubbur/config.toml", "[shell]\nprogram = '/nope/shell'\n");
    app.open(&[]);
    assert_eq!(app.ask("echo fine;"), "fine");
    app.leave();
}

#[test]
fn it_opens_in_the_folder_it_is_given() {
    let mut app = App::prepare("folder");
    app.open(&["/usr/share"]);
    assert_eq!(app.ask("pwd;"), "/usr/share");
    app.titled("📁 kubbur - /usr/share");
    app.run("sleep 50");
    app.titled("⏳ sleep - /usr/share");
    app.key("ctrl+c");
    app.titled("📁 kubbur - /usr/share");
    app.leave();
}

#[test]
fn windows_of_any_size() {
    let mut app = App::start("sizes");
    let size = |app: &App| app.ask("stty size;");
    assert_eq!(size(&app), format!("{ROWS} {COLUMNS}"));
    let [_, _, width, height] = app.place();
    let (w, h) = ((width - 2 * PADDING) / COLUMNS, (height - 2 * PADDING) / ROWS);
    let resize = |app: &App, width: i32, height: i32| {
        app.xdotool(&["getactivewindow", "windowsize", "--sync", &width.to_string(), &height.to_string()]);
        pause(300);
    };
    resize(&app, 40 * w + 2 * PADDING, 10 * h + 2 * PADDING);
    assert_eq!(size(&app), "10 40");
    // A little more is not another column.
    resize(&app, 41 * w + 2 * PADDING - 1, 11 * h + 2 * PADDING - 1);
    assert_eq!(size(&app), "10 40");
    // Nothing is told less than this, as zsh could not take it.
    resize(&app, 5, 5);
    resize(&app, 1200, 30);
    resize(&app, 30, 900);
    resize(&app, width, height);
    assert_eq!(size(&app), format!("{ROWS} {COLUMNS}"));

    // Bigger letters, smaller ones, and as they were.
    app.key("super+plus super+plus super+plus");
    let columns = |text: String| text.split(' ').nth(1).unwrap().parse::<i32>().unwrap();
    assert!(columns(size(&app)) < COLUMNS);
    app.key("super+0 super+minus super+minus");
    assert!(columns(size(&app)) > COLUMNS);
    app.key("super+0");
    assert_eq!(size(&app), format!("{ROWS} {COLUMNS}"));
    app.leave();
}

// --- looks -------------------------------------------------------------------

#[test]
fn colours_are_drawn_as_they_are_meant() {
    let app = App::start("colours");
    app.run("clear; printf '\\e[41m  \\e[42m  \\e[48;5;208m  \\e[48;2;1;2;3m  \\e[0m  \\e[7m  \\e[0m\\n\\u2588\\u2580\\u2584\\n'; printf '\\e[?25l'");
    pause(300);
    let picture = app.picture();
    let text = [0xd5, 0xd9, 0xde];
    for (column, colour) in [(0, [0xe0, 0x6c, 0x66]), (2, [0x8f, 0xbf, 0x7a]), (4, [255, 135, 0]), (6, [1, 2, 3]), (8, GROUND), (10, text)] {
        assert!(picture.full(column, 0, colour) && picture.full(column + 1, 0, colour), "column {column}: {:?}", picture.count(column, 0, colour));
    }
    assert!(picture.full(0, 1, text));
    for column in [1, 2] {
        let (half, all) = picture.count(column, 1, text);
        assert!((half * 2 - all).abs() <= all / 8, "{half} of {all}");
    }
    // Letters are in their cells: something of each, and nothing next to them.
    app.run("clear; echo 'H H'; echo");
    pause(300);
    let picture = app.picture();
    let empty = |column| picture.count(column, 0, GROUND);
    assert!(empty(0).0 < empty(0).1 && empty(1).0 == empty(1).1 && empty(2).0 < empty(2).1, "{:?}", [0, 1, 2].map(empty));
}

#[test]
fn lines_are_drawn_where_they_belong() {
    let app = App::start("lines");
    app.run("clear; printf '\\e[9m  \\e[0m  \\e[4m  \\e[0m\\n\\n'");
    pause(300);
    let picture = app.picture();
    let height = (picture.height - 2 * PADDING) / ROWS;
    let width = (picture.width - 2 * PADDING) / COLUMNS;
    // How far down in the cell there is anything, in hundredths.
    let drawn = |column: i32| {
        let rows = (0..height).filter(|y| picture.at(PADDING + column * width + width / 2, PADDING + y) != GROUND);
        rows.map(|y| y * 100 / height).collect::<Vec<_>>()
    };
    let (through, none, under) = (drawn(0), drawn(2), drawn(4));
    assert!(!through.is_empty() && through.iter().all(|y| (35..70).contains(y)), "{through:?}");
    assert!(!under.is_empty() && under.iter().all(|y| (75..100).contains(y)), "{under:?}");
    assert_eq!(none, []);
}

#[test]
fn a_changed_config_is_used_when_you_come_back() {
    let app = App::start("config");
    let first = app.active().unwrap();
    assert_eq!(app.background(), GROUND);
    app.key("super+n");
    app.shells(2);
    wait("the second window", || app.active().filter(|id| *id != first));
    let second = app.active().unwrap();
    let back = |app: &App, id: &str| {
        app.xdotool(&["windowactivate", "--sync", id]);
        pause(300);
    };
    app.write(".config/kubbur/config.toml", &format!("theme = 'light'\n{CONFIG}[tints]\n'/usr' = '#2a1515'\n"));
    back(&app, &first);
    assert_eq!(app.background(), LIGHT);
    // In both of them.
    back(&app, &second);
    assert_eq!(app.background(), LIGHT);
    // A folder can have a colour.
    app.run("cd /usr/lib");
    app.titled("📁 kubbur - /usr/lib");
    assert_eq!(app.background(), [0x2a, 0x15, 0x15]);
    app.run("cd");
    app.titled("📁 kubbur - ~");
    assert_eq!(app.background(), LIGHT);
    // With a mistake in it things stay as they are.
    pause(1100);
    app.write(".config/kubbur/config.toml", "theme = 'dark'\n");
    back(&app, &first);
    assert_eq!(app.background(), LIGHT);
    assert_eq!(app.ask("echo fine;"), "fine");
}

#[test]
fn a_mistake_in_the_config_does_not_keep_it_from_opening() {
    let mut app = App::prepare("broken-config");
    app.write(".config/kubbur/config.toml", "[font]\nsize = 'big'\n");
    app.open(&[]);
    assert_eq!(app.background(), GROUND);
    assert_eq!(app.ask("echo fine;"), "fine");
    app.leave();
}

// --- everything at once ------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as usize % n
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

/// Keys, clicks, sizes and output in any order. It has to be there in the end, and to work.
#[test]
fn anything_in_any_order_leaves_it_working() {
    // Nothing that closes the shell, and no letters that are a command together.
    const KEYS: &[&str] = &[
        "Return", "Return", "Escape", "Escape", "Up", "Down", "Left", "Right", "Home", "End", "Prior", "Next", "BackSpace", "Delete", "Tab", "q", "j", "q", "space",
        "ctrl+c", "ctrl+l", "ctrl+u", "ctrl+a", "alt+b", "alt+Return", "shift+Return", "shift+Prior", "shift+Next", "super+Up", "super+Up", "super+Down", "super+Return",
        "super+c", "super+shift+c", "super+v", "super+k", "super+f", "super+f", "super+g", "super+shift+g", "super+p", "super+i", "super+plus", "super+minus", "super+0",
        "super+Home", "super+End", "super+Left", "super+Right", "super+BackSpace", "F5", "ctrl+Tab", "super+1", "super+9",
    ];
    const LINES: &[&str] = &[
        "seq 1 200", "false", "echo j q j", "printf '\\e[?1049h'", "printf '\\e[?1049l'", "printf '\\e[?1003h\\e[?1006h'", "printf '\\e[?1003l'", "printf '\\ec'",
        "printf 'no line feed'", "printf '日本 %.0s' {1..60}", "printf '\\e[5;10r\\e[3S'", "sleep 0.2", "clear", "printf '\\e[?2026h'", "printf '\\e[31;44;4mq\\n'",
        "cat ~/.zshrc", "printf '\\e]0;j\\a'", "head -c 3000 /dev/urandom", "cd /usr", "cd",
    ];
    let env = |name: &str| std::env::var(name).ok().and_then(|value| value.parse::<u64>().ok());
    let seed = env("KUBBUR_APP_SEED").unwrap_or(1);
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut app = App::prepare("anything");
    app.write(".config/kubbur/config.toml", &format!("{CONFIG}[ask]\ncommand = ['echo', 'echo', 'j']\n"));
    app.open(&[]);
    let (window, mut done) = (app.active().unwrap(), Vec::new());
    for _ in 0..env("KUBBUR_APP_STEPS").unwrap_or(250) {
        let step = match rng.below(20) {
            0..=10 => vec!["key".to_string(), "--delay".into(), "2".into(), rng.pick(KEYS).into()],
            11..=13 => vec!["type".into(), "--delay".into(), "1".into(), format!("{}\n", rng.pick(LINES))],
            14 | 15 => {
                // In the window, or clicks would go elsewhere.
                let [_, _, width, height] = app.place();
                vec!["mousemove".into(), "--window".into(), window.clone(), rng.below(width as usize).to_string(), rng.below(height as usize).to_string()]
            },
            16 | 17 => vec!["click".into(), "--repeat".into(), (1 + rng.below(3)).to_string(), rng.pick(&["1", "1", "1", "3", "4", "4", "5"]).into()],
            18 => vec![rng.pick(&["mousedown", "mouseup"]).into(), "1".into()],
            _ => vec!["windowsize".into(), "--sync".into(), window.clone(), (20 + rng.below(1200)).to_string(), (20 + rng.below(900)).to_string()],
        };
        app.xdotool(&step.iter().map(String::as_str).collect::<Vec<_>>());
        // It can have left the window from under the mouse.
        if step[0] == "windowsize" {
            app.xdotool(&["mousemove", "--window", &window, "5", "5"]);
        }
        done.push(step.join(" "));
        assert!(app.running(), "seed {seed}: gone after {} steps: {:?}", done.len(), &done[done.len().saturating_sub(12)..]);
    }
    // Out of whatever it is in.
    app.xdotool(&["mouseup", "1"]);
    app.key("Escape Escape ctrl+c ctrl+c ctrl+u");
    app.run("");
    app.run("printf '\\ec'; stty sane; cd");
    pause(300);
    assert_eq!(app.ask("echo fine;"), "fine", "seed {seed}: {done:?}");
    app.leave();
}
