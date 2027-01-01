//! One shell: PTY, emulator state and the threads that move bytes between them.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use crate::blocks::{self, Blocks};
use crate::config::{self, Config};
use crate::notify::{self, Note};
use crate::numbers::{self, Numbers};
use crate::osc::{Mark, Scanner, Segment};
use crate::pty::Pty;
use crate::sys;
pub use crate::term::Size;
use crate::term::grid::{Column, Line, Point};
use crate::term::parser::Processor;
use crate::term::{self, Event, Term, TermMode};

/// Bytes parsed per lock, so a flood of output cannot starve drawing.
const READ_SIZE: usize = 64 * 1024;

/// What a session tells its window.
pub enum Notice {
    Changed,
    Exited,
    /// A command that ran long enough to announce has ended.
    Finished(Note),
    /// The shell moved to another folder.
    Cwd(#[allow(dead_code)] Waiting),
    Term(Event, #[allow(dead_code)] Waiting),
}

/// Events the window has not got to yet. A program can print them faster than any window can
/// act on them; more than this and further ones are dropped, or they would fill the memory.
const MAX_WAITING: usize = 1000;

/// Goes along with such an event and counts it off when that has been dealt with.
pub struct Waiting(Arc<AtomicUsize>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub type NotifyFn = dyn Fn(Notice) + Send + Sync;

/// Replies to the program's queries that may wait for the PTY to take them; more than
/// this and the program is not reading, so further ones are dropped.
const MAX_QUEUED_REPLIES: usize = 64 * 1024;

/// What goes to the PTY. Replies are counted so a program that asks and never reads
/// cannot make them pile up; what the user types or pastes is never dropped.
pub enum Out {
    Input(Vec<u8>),
    Reply(Vec<u8>),
}

#[derive(Clone)]
pub struct Listener {
    writer: Sender<Out>,
    /// Bytes of replies sent and not yet written.
    replies: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    notify: Arc<NotifyFn>,
}

impl Listener {
    fn new(writer: Sender<Out>, notify: Arc<NotifyFn>) -> Self {
        Self { writer, replies: Arc::default(), waiting: Arc::default(), notify }
    }

    fn tell(&self, notice: impl FnOnce(Waiting) -> Notice) {
        if self.waiting.load(Ordering::Relaxed) < MAX_WAITING {
            self.waiting.fetch_add(1, Ordering::Relaxed);
            (self.notify)(notice(Waiting(self.waiting.clone())));
        }
    }

    /// Answers a program's query. Never blocks: the reader thread calls this too.
    fn reply(&self, text: String) {
        if self.replies.load(Ordering::Relaxed) < MAX_QUEUED_REPLIES {
            self.replies.fetch_add(text.len(), Ordering::Relaxed);
            drop(self.writer.send(Out::Reply(text.into_bytes())));
        }
    }
}

/// A lock that goes to whoever asked first. Without it the thread that reads a flood of output
/// takes it again and again, and drawing waits.
pub struct FairMutex<T> {
    data: Mutex<T>,
    next: Mutex<()>,
}

impl<T> FairMutex<T> {
    fn new(data: T) -> Self {
        Self { data: Mutex::new(data), next: Mutex::new(()) }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let _next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct State {
    pub term: Term,
    pub blocks: Blocks,
    pub cwd: Option<PathBuf>,
    /// Counts every change to the screen or scrollback, so search knows when to rescan.
    pub changes: u64,
    /// Commands at least this slow are reported with `Notice::Finished`.
    pub notify_after: Option<Duration>,
    listener: Listener,
    parser: Processor,
    scanner: Scanner,
    /// Launch-config commands, typed one per prompt.
    queued: VecDeque<String>,
    drop_history: bool,
    /// While `cat` prints a file.
    numbers: Option<Numbers>,
    /// Block being typed into, and how often its prompt has been drawn.
    input: (u64, u32),
}

impl State {
    fn new(size: Size, scrollback: usize, listener: Listener, queued: Vec<String>) -> Self {
        // A double click takes a word without the number or tab before it.
        let separators = format!("{}{}{}", term::SEPARATORS, numbers::SPACE, numbers::TAB);
        Self {
            term: Term::new(size, scrollback, separators),
            blocks: Blocks::default(),
            cwd: None,
            changes: 0,
            notify_after: None,
            listener,
            parser: Processor::new(),
            scanner: Scanner::default(),
            queued: queued.into(),
            drop_history: false,
            numbers: None,
            input: (0, 0),
        }
    }

    /// What bytes from a shell make of it, with nobody listening.
    #[cfg(test)]
    pub(crate) fn of(size: Size, history: usize, bytes: &[u8]) -> Self {
        let mut state = Self::new(size, history, Listener::new(channel().0, Arc::new(|_| {})), Vec::new());
        state.advance(bytes);
        state
    }

    pub fn resize(&mut self, size: Size) {
        self.changes += 1;
        self.term.resize(size);
    }

    /// Forget what the shell's next "clear screen" pushes into scrollback.
    pub fn drop_history_on_clear(&mut self) {
        self.drop_history = true;
    }

    pub fn advance(&mut self, bytes: &[u8]) {
        self.changes += 1;
        let mut scanner = std::mem::take(&mut self.scanner);
        scanner.feed(bytes, |segment| match segment {
            Segment::Data(data) => match &mut self.numbers {
                Some(numbers) => numbers.print(&mut self.term, &mut self.parser, data),
                None => self.parser.advance(&mut self.term, data),
            },
            Segment::Mark(mark) => self.mark(mark),
        });
        self.scanner = scanner;
        self.pass_on();
        if self.drop_history && self.term.grid().history_size() > 0 {
            self.term.clear_history();
            self.drop_history = false;
        }
    }

    /// What programs have asked for goes to the window, or back to them.
    fn pass_on(&mut self) {
        for event in self.term.take_events() {
            match event {
                Event::Reply(text) => self.listener.reply(text),
                event => self.listener.tell(|waiting| Notice::Term(event, waiting)),
            }
        }
    }

    /// Handles bytes from the PTY and returns when a synchronized update must be cut off.
    fn read(&mut self, bytes: &[u8], deadline: Option<Instant>) -> Option<Instant> {
        // Constant output never lets select() go idle, so the clock is checked here too,
        // but only while an update is pending.
        if deadline.is_some_and(|at| Instant::now() >= at) {
            self.expire_sync();
        }
        self.advance(bytes);
        self.sync_deadline()
    }

    /// Shows what a synchronized update is still holding back.
    fn expire_sync(&mut self) {
        self.parser.stop_sync(&mut self.term);
        self.pass_on();
        self.changes += 1;
    }

    /// Output that did not end its last line would have the prompt behind it, and a block is found by
    /// how its rows begin. zsh starts a line of its own there, bash does not.
    fn fresh_line(&mut self) {
        if self.term.grid().cursor.point.column.0 > 0 {
            self.term.carriage_return();
            self.term.linefeed();
        }
    }

    /// Many prompts begin with a blank line, to stand apart from what is above. At the top of the
    /// screen there is nothing above, so the prompt goes there instead.
    fn close_gap(&mut self) {
        let grid = self.term.grid();
        let top = &grid[Line(0)];
        if grid.cursor.point == Point::new(Line(1), Column(0)) && top.is_empty() {
            self.term.goto(0, 0);
        }
    }

    /// The same for a first prompt that prints its blank line after the mark: in a new tab Kubbur's
    /// hook still runs before the prompt's own. The prompt is there by now, so it moves up.
    fn lift_prompt(&mut self) {
        let grid = self.term.grid();
        let cursor = grid.cursor.point;
        let blank = |line| grid[Line(line)].is_empty();
        if grid.history_size() == 0 && cursor.line >= Line(1) && blank(0) && !blank(1) {
            self.term.goto(0, 0);
            self.term.delete_lines(1);
            // Where the blank line went.
            self.term.clear_history();
            self.term.goto(cursor.line.0 - 1, cursor.column.0);
        }
    }

    fn mark(&mut self, mark: Mark) {
        // A prompt or command starting ends whatever frame was being drawn, and the text
        // before the mark must be on the grid first or the tag lands on the wrong cells.
        // A program with a frame open across a mark (tmux around a nested shell) just gets
        // that frame shown early.
        if !matches!(mark, Mark::Cwd(_)) && self.sync_deadline().is_some() {
            self.expire_sync();
        }
        // Also when cat was stopped before it could say that it was done.
        if !matches!(mark, Mark::Cwd(_))
            && self.numbers.take().is_some()
        {
            Numbers::end(&mut self.term);
        }
        match mark {
            Mark::Numbers(lines) => self.numbers = lines.map(Numbers::new),
            Mark::PromptStart(source) => {
                self.fresh_line();
                self.close_gap();
                self.input = (self.blocks.begin(source), 0);
                self.term.set_tag(Some(self.input));
            },
            Mark::InputReady => {
                if !self.blocks.at_prompt() {
                    return;
                }
                self.input.1 += 1;
                self.term.set_tag(Some(self.input));
                // Drawn again after a resize, say: not a new prompt.
                if self.input.1 > 1 {
                    return;
                }
                self.lift_prompt();
                if let Some(command) = self.queued.pop_front() {
                    let _ = self.listener.writer.send(Out::Input(format!("{command}\r").into_bytes()));
                }
            },
            Mark::CommandStart(command) => {
                self.drop_history = false;
                self.term.set_tag(None);
                let command = command
                    .unwrap_or_else(|| blocks::typed_text(&self.term, self.input.0, self.input.1));
                self.blocks.start_command(command);
            },
            Mark::CommandEnd(exit, source) => {
                self.term.set_tag(None);
                // Costs a clone of the command per finished command, and only when slow enough.
                let id = self.blocks.finish_command(exit, source);
                let note = id.and_then(|id| self.blocks.get(id)).zip(self.notify_after);
                if let Some(note) = note.and_then(|(block, min)| notify::describe(block, min)) {
                    (self.listener.notify)(Notice::Finished(note));
                }
            },
            Mark::Cwd(path) => {
                if self.cwd.as_ref() != Some(&path) {
                    self.cwd = Some(path);
                    self.listener.tell(Notice::Cwd);
                }
            },
        }
    }

    fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_deadline()
    }

    /// What moves the shell's cursor to a cell that was clicked, if that is in the line being typed.
    pub fn move_cursor(&self, to: Point) -> Option<Vec<u8>> {
        if self.alt_screen() || !self.blocks.at_prompt() || self.input.1 == 0 {
            return None;
        }
        let shell = self.blocks.shell()?;
        let distance = blocks::typed_distance(&self.term, self.input, to).filter(|n| *n != 0)?;
        match shell {
            // Not arrow keys: at the end of the line Right takes the suggestion.
            "zsh" => Some(format!("\x1b[7991;{distance}~").into_bytes()),
            "bash" => {
                let key: &[u8] = match (distance > 0, self.term.mode().contains(TermMode::APP_CURSOR)) {
                    (true, true) => b"\x1bOC",
                    (true, false) => b"\x1b[C",
                    (false, true) => b"\x1bOD",
                    (false, false) => b"\x1b[D",
                };
                Some(key.repeat(distance.unsigned_abs() as usize))
            },
            _ => None,
        }
    }

    pub fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }
}

pub struct Spawn {
    pub size: Size,
    pub cell: (u16, u16),
    pub dir: Option<PathBuf>,
    pub run: Vec<String>,
    /// Printed above the first prompt.
    pub greeting: Option<String>,
}

pub struct Session {
    pub state: Arc<FairMutex<State>>,
    pty: Option<Pty>,
    listener: Listener,
    changed: Arc<AtomicBool>,
    /// Closing this end stops the reader, which otherwise keeps the PTY open.
    stop: Option<UnixStream>,
}

impl Session {
    pub fn spawn(config: &Config, spawn: Spawn, notify: impl Fn(Notice) + Send + Sync + 'static) -> std::io::Result<Self> {
        let notify: Arc<NotifyFn> = Arc::new(notify);
        let dir = spawn.dir.filter(|d| d.is_dir()).unwrap_or_else(config::home);
        let start = |(program, args): (String, Vec<String>)| {
            let mut command = Command::new(program);
            command.args(args).envs(environment(config));
            Pty::open(command, &dir, spawn.size, spawn.cell)
        };
        let mut trouble = None;
        let pty = if config.shell.program.is_empty() {
            start(login_shell())?
        } else {
            match start((config.shell.program.clone(), config.shell.args.clone())) {
                // Without a shell there is no window, and so no way to see why or to fix the config.
                Err(e) => {
                    trouble = Some(format!("{e}.\r\nThis is your login shell instead. See shell.program in config.toml (Cmd+,).\r\n"));
                    start(login_shell())?
                },
                pty => pty?,
            }
        };

        let (writer, outgoing) = channel::<Out>();
        let listener = Listener::new(writer, notify.clone());
        let mut sink = pty.file.try_clone()?;
        let queued = listener.replies.clone();
        std::thread::Builder::new().name("pty-write".into()).spawn(move || {
            while let Ok(out) = outgoing.recv() {
                let bytes = match out {
                    Out::Input(bytes) => bytes,
                    Out::Reply(bytes) => {
                        queued.fetch_sub(bytes.len(), Ordering::Relaxed);
                        bytes
                    },
                };
                if sink.write_all(&bytes).is_err() {
                    break;
                }
            }
        })?;

        let mut state = State::new(spawn.size, config.scrollback, listener.clone(), spawn.run);
        state.notify_after = notify::threshold(config);
        for text in [trouble, spawn.greeting].into_iter().flatten() {
            state.advance(text.as_bytes());
        }
        let state = Arc::new(FairMutex::new(state));
        let changed = Arc::new(AtomicBool::new(false));
        let source = pty.file.try_clone()?;
        let (shared, flag) = (state.clone(), changed.clone());
        let (stop, stopped) = UnixStream::pair()?;
        std::thread::Builder::new()
            .name("pty-read".into())
            .spawn(move || read_loop(source, stopped, &shared, &flag, &*notify))?;

        Ok(Self { state, pty: Some(pty), listener, changed, stop: Some(stop) })
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.listener.writer.send(Out::Input(bytes.into()));
    }

    /// For answers to a program's queries, which are dropped when it does not read them.
    pub fn reply(&self, text: String) {
        self.listener.reply(text);
    }

    /// A program is asking for a password: it reads whole lines and does not show what is typed.
    /// Shells turn the echo off too, but take key by key. ssh asks on its own; what runs at its
    /// far end cannot be seen from here.
    #[cfg(any(target_os = "macos", test))]
    pub fn hides_typing(&self) -> bool {
        self.pty.as_ref().is_some_and(|pty| sys::hides_typing(&pty.file))
    }

    /// Call before drawing; output arriving later will notify again.
    pub fn acknowledge(&self) {
        self.changed.store(false, Ordering::Release);
    }

    pub fn resize(&mut self, size: Size, cell: (u16, u16)) {
        self.state.lock().resize(size);
        if let Some(pty) = &self.pty {
            pty.resize(size, cell);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop = None;
        let Some(mut pty) = self.pty.take() else { return };
        // Hang up on whatever is in the foreground too, not just the shell.
        if let Some(group) = sys::foreground(&pty.file) {
            sys::kill(-group, sys::SIGHUP);
        }
        // Dropping the PTY hangs up the shell and waits for it; don't make the UI wait too.
        std::thread::spawn(move || {
            // A Mac does not let a program end while something it printed is unread, and nobody
            // reads any more: throw it away until the shell is gone.
            pty.hang_up();
            let deadline = Instant::now() + Duration::from_secs(2);
            while !pty.has_ended() {
                if Instant::now() > deadline {
                    // It ignores the signal. With something else in its place the terminal closes.
                    // Not sooner: macOS once hung opening a terminal while others closed this way.
                    if let Ok(null) = File::open("/dev/null") {
                        sys::replace(&pty.file, &null);
                    }
                    break;
                }
                sys::discard(&pty.file);
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(pty);
        });
    }
}

fn read_loop(mut source: File, stopped: UnixStream, state: &FairMutex<State>, changed: &AtomicBool, notify: &NotifyFn) {
    let mut buf = vec![0; READ_SIZE];
    let mut deadline: Option<Instant> = None;
    loop {
        match wait(&source, &stopped, deadline) {
            Wake::Stop => return,
            Wake::Timeout => {
                // A program that begins a synchronized update and never ends it must not freeze the view.
                state.lock().expire_sync();
                deadline = None;
            },
            Wake::Data => match source.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    deadline = state.lock().read(&buf[..n], deadline);
                },
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            },
        }
        if !changed.swap(true, Ordering::AcqRel) {
            notify(Notice::Changed);
        }
    }
    notify(Notice::Exited);
}

enum Wake {
    Data,
    Timeout,
    Stop,
}

fn wait(source: &File, stopped: &UnixStream, deadline: Option<Instant>) -> Wake {
    loop {
        let left = deadline.map(|at| at.saturating_duration_since(Instant::now()));
        match sys::wait([source.as_raw_fd(), stopped.as_raw_fd()], left) {
            Ok([_, true]) => return Wake::Stop,
            Ok([false, false]) => return Wake::Timeout,
            // Interrupted by a signal; any other failure will show up in read().
            Err(e) if e.kind() == ErrorKind::Interrupted => {},
            _ => return Wake::Data,
        }
    }
}

/// Your login shell, the way Terminal.app starts it but without "Last login" on top.
#[cfg(target_os = "macos")]
fn login_shell() -> (String, Vec<String>) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let Ok(user) = std::env::var("USER") else { return (shell, vec!["-l".into()]) };
    let name = shell.rsplit('/').next().unwrap_or("zsh");
    let exec = format!("exec -a -{name} {shell}");
    ("/usr/bin/login".into(), ["-qflp", &user, "/bin/zsh", "-fc", &exec].map(String::from).to_vec())
}

#[cfg(not(target_os = "macos"))]
fn login_shell() -> (String, Vec<String>) {
    (std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()), Vec::new())
}

fn environment(config: &Config) -> HashMap<String, String> {
    let mut env = HashMap::from([
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), "kubbur".into()),
        ("TERM_PROGRAM_VERSION".into(), crate::VERSION.into()),
    ]);
    // Finder starts apps without a locale, which breaks non-ASCII input in the shell.
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|v| std::env::var_os(v).is_none_or(|v| v.is_empty())) {
        env.insert("LANG".into(), "en_US.UTF-8".into());
    }
    if config.shell.integration {
        match unpack_integration() {
            Ok(dir) => {
                if let Ok(original) = std::env::var("ZDOTDIR") {
                    env.insert("KUBBUR_ZDOTDIR".into(), original);
                }
                env.insert("ZDOTDIR".into(), dir.to_string_lossy().into_owned());
                env.insert("KUBBUR_SSH".into(), (config.shell.ssh as u8).to_string());
                env.insert("KUBBUR_SUGGESTIONS".into(), (config.shell.suggestions as u8).to_string());
            },
            Err(e) => crate::error!("shell integration unavailable: {e}"),
        }
    }
    env
}

const ZSHENV: &str = include_str!("../shell/zshenv");
const ZSH: &str = include_str!("../shell/kubbur.zsh");

/// What the ssh wrapper runs on the other machine: a small script with the
/// integration files as arguments, base64-encoded to get past any login shell.
/// Some SSH servers (Dropbear) take at most 9000 bytes of command, so the files
/// are sent without comments, blank lines and the parts only the local machine uses.
fn remote_command() -> String {
    let encode = |text: &str| crate::base64::encode(minimal(text).as_bytes());
    let script: Vec<&str> = lines(include_str!("../shell/remote.sh")).collect();
    let files = [ZSHENV, ZSH, include_str!("../shell/kubbur.bash")].map(encode).join(" ");
    // Joined to one line; it must not contain single quotes.
    format!("exec sh -c '{}' kubbur {files}", script.join(" "))
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The file without comment-only and blank lines, without indentation, and without what sits between
/// `# [local]` and `# [end]`. None of the files has a here-document or a string
/// spanning lines, which this would harm.
fn minimal(text: &str) -> String {
    let mut skipping = false;
    let mut out = String::new();
    for line in text.lines() {
        match line.trim() {
            "# [local]" => skipping = true,
            "# [end]" => skipping = false,
            l if skipping || l.is_empty() || l.starts_with('#') => {},
            l => {
                out.push_str(l);
                out.push('\n');
            },
        }
    }
    out
}

fn unpack_integration() -> std::io::Result<PathBuf> {
    // Threads of one process would share the temporary file's name below.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock();
    let dir = config::data_dir().join("zsh");
    std::fs::create_dir_all(&dir)?;
    for (name, text) in [
        (".zshenv", ZSHENV),
        ("kubbur.zsh", ZSH),
        ("ssh-command", &remote_command()),
    ] {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            // Rename into place so a shell starting right now never reads half a file.
            let temp = dir.join(format!("{name}.{}", std::process::id()));
            std::fs::write(&temp, text)?;
            std::fs::rename(temp, path)?;
        }
    }
    Ok(dir)
}

#[cfg(test)]
pub(crate) mod fuzz;
#[cfg(test)]
mod tests;
