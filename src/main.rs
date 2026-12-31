/// Says on stderr what went wrong. Nothing happens if that is closed.
macro_rules! error {
    ($($message:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "kubbur: {}", format_args!($($message)*));
    }};
}
pub(crate) use error;

mod ask;
mod base64;
mod blocks;
mod config;
mod flags;
mod fonts;
mod gpu;
mod keys;
#[cfg(target_os = "macos")]
mod mac;
mod notify;
mod numbers;
#[cfg(target_os = "macos")]
mod objc;
mod osc;
mod pty;
mod render;
mod restore;
mod search;
mod session;
mod sys;
mod tab;
mod term;
mod tint;
mod toml;
mod update;
mod window;
mod word;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::SystemTime;

use config::{Config, Launch, Theme};
#[cfg(target_os = "macos")]
use mac::Clipboard;
use render::Renderer;
use restore::{Closed, Saver};
use session::{Notice, Session, Size, Spawn};
use tab::{Action, Tab};
#[cfg(not(target_os = "macos"))]
use window::Clipboard;
use window::{Event, Pixels, Window, WindowEvent, WindowId};

/// What the threads have to say.
enum Message {
    Session(WindowId, Notice),
    Answer(WindowId, u64, Result<String, String>),
}

/// The way for them to say it.
#[derive(Clone)]
struct Post(Sender<Message>);

impl Post {
    fn send(&self, message: Message) {
        // Nobody listens any more when the program is ending.
        if self.0.send(message).is_ok() {
            window::wake();
        }
    }
}

#[derive(Default)]
struct Open {
    /// Open as a tab next to this window instead of in a new one.
    beside: Option<WindowId>,
    dir: Option<PathBuf>,
    run: Vec<String>,
    title: Option<String>,
}

fn start_shell(config: &Config, post: &Post, window: &Window, spawn: Spawn) -> Result<Session, String> {
    let (id, post) = (window.id(), post.clone());
    Session::spawn(config, spawn, move |notice| post.send(Message::Session(id, notice)))
        .map_err(|e| format!("could not start the shell: {e}"))
}

struct App {
    config: Config,
    theme: Theme,
    config_modified: Option<SystemTime>,
    /// Shown in the first window.
    warning: Option<String>,
    /// The day whose word was last shown.
    word_shown: Option<i64>,
    /// Said once, in the first tab.
    update: Option<String>,
    /// Look for a newer version once the windows are open.
    updates: bool,
    start_dir: Option<PathBuf>,
    start_launch: Option<Launch>,
    /// No DIR and no --launch: reopen what was open before, and remember what is open now.
    plain_start: bool,
    saver: Saver,
    /// Tabs closed by hand, for Cmd+Shift+T.
    closed: Closed,
    /// Cmd+Q: stop saving, keep the file.
    quitting: bool,
    /// Windows in the order they were opened, so what is saved does not shuffle.
    order: Vec<WindowId>,
    renderer: Option<Renderer>,
    tabs: HashMap<WindowId, Tab>,
    post: Post,
    messages: Receiver<Message>,
    clipboard: Option<Clipboard>,
}

impl App {
    fn open(&mut self, open: Open) -> Option<WindowId> {
        match self.try_open(open) {
            Ok(id) => Some(id),
            Err(e) => {
                crate::error!("could not open a window: {e}");
                match self.tabs.values_mut().next() {
                    Some(tab) => tab.notice(format!("Could not open a window: {e}")),
                    None => window::quit(),
                }
                None
            },
        }
    }

    fn try_open(&mut self, open: Open) -> Result<WindowId, String> {
        let config = &self.config;
        let dark = self.theme.background.iter().map(|v| *v as u32).sum::<u32>() < 384;
        let window = Window::new(dark)?;
        #[cfg(target_os = "macos")]
        window.set_option_as_alt(mac::option_as_alt(&config.option_as_alt));

        let mut greeting = config.word_of_the_day.then(|| word::today(&mut self.word_shown)).flatten();
        if let Some(update) = self.update.take() {
            greeting.get_or_insert_default().push_str(&update);
        }

        // The first window waits a while for the GPU and the fonts. The shell does not need
        // either to start, so it starts now at the configured size and is resized once the
        // cell size is known.
        let guess = Size {
            columns: (config.window.columns as usize).max(tab::MIN_COLUMNS),
            rows: (config.window.rows as usize).max(tab::MIN_ROWS),
        };
        let early = (self.renderer.is_none() && open.beside.is_none())
            .then(|| start_shell(config, &self.post, &window, Spawn { size: guess, cell: (0, 0), dir: open.dir.clone(), run: open.run.clone(), greeting: greeting.take() }))
            .transpose()?;

        let target = match &self.renderer {
            Some(renderer) => renderer.add_window(&window)?,
            None => {
                let (renderer, target) = Renderer::new(&window, config.font.clone())?;
                self.renderer = Some(renderer);
                target
            },
        };
        let gpu = self.renderer.as_mut().unwrap();
        let mut warning = self.warning.take();
        let metrics = match gpu.metrics(config.font.size, window.scale()) {
            Ok(metrics) => metrics,
            Err(e) => {
                warning.get_or_insert(e);
                gpu.set_font(config::Font { size: config.font.size, ..Default::default() });
                gpu.metrics(config.font.size, window.scale())?
            },
        };

        let padding = tab::padding(config, &window);
        let neighbour = open.beside.and_then(|id| self.tabs.get(&id));
        let wanted = match neighbour {
            Some(tab) => tab.window.size(),
            None => Pixels {
                width: (config.window.columns as f32 * metrics.cell_width + 2.0 * padding) as u32,
                height: (config.window.rows as f32 * metrics.cell_height + 2.0 * padding) as u32,
            },
        };
        // A window the GPU cannot draw would only be a busy loop of failed frames.
        let limit = gpu.max_surface();
        let wanted = Pixels { width: wanted.width.min(limit), height: wanted.height.min(limit) };
        window.resize(wanted);
        let size = tab::grid_size(wanted, &metrics, padding);

        let dir_started = open.dir.clone().filter(|d| d.is_dir());
        let id = window.id();
        let cell = (metrics.cell_width as u16, metrics.cell_height as u16);
        let session = match early {
            Some(mut session) => {
                session.resize(size, cell);
                session
            },
            None => start_shell(config, &self.post, &window, Spawn { size, cell, dir: open.dir, run: open.run, greeting })?,
        };

        #[cfg(target_os = "macos")]
        {
            mac::blend_title_bar(&window, self.theme.background);
            if let Some(tab) = neighbour {
                mac::add_tab(&tab.window, &window);
            }
        }
        window.show();
        window.focus();

        let mut tab = Tab::new(window, target, session, metrics, size, padding, open.title);
        tab.resized(gpu, tab.window.size());
        if let Some(warning) = warning {
            tab.notice(warning);
        }
        tab.start_dir = dir_started;
        self.tabs.insert(id, tab);
        self.order.push(id);
        Ok(id)
    }

    /// Puts a new window a little down and to the right of another, so that both can be seen.
    fn step_aside(&self, new: Option<WindowId>, from: Option<WindowId>) {
        let find = |id: Option<WindowId>| Some(&self.tabs.get(&id?)?.window);
        let (Some(new), Some(from)) = (find(new), find(from)) else { return };
        new.step_aside(from);
    }

    /// `restored` is a saved session: a folder that is gone is no news then.
    fn launch(&mut self, launch: Launch, restored: bool) {
        let mut front = None;
        let mut previous = self.order.last().copied();
        for window in launch.windows {
            let mut first = None;
            let mut last = None;
            for tab in window.tabs {
                let dir = tab.dir.as_deref().map(config::expand_home);
                let missing = dir.clone().filter(|d| !d.is_dir());
                last = self.open(Open { beside: last, dir, run: tab.run, title: tab.title });
                if let (Some(missing), Some(tab)) = (missing.filter(|_| !restored), last.and_then(|id| self.tabs.get_mut(&id))) {
                    tab.notice(format!("{} does not exist, so this tab opened in your home folder.", missing.display()));
                }
                if first.is_none() {
                    // Before its other tabs join it.
                    self.step_aside(last, previous);
                    first = last;
                }
            }
            if let Some(tab) = first.and_then(|id| self.tabs.get(&id)) {
                tab.window.focus();
            }
            front = front.or(first);
            previous = first.or(previous);
        }
        // The first has the word of the day.
        if let Some(tab) = front.and_then(|id| self.tabs.get(&id)) {
            tab.window.focus();
        }
    }

    fn act(&mut self, id: WindowId, action: Action) {
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        match action {
            Action::NewTab => {
                let dir = tab.directory();
                self.open(Open { beside: Some(id), dir, ..Default::default() });
                self.save_session();
            },
            Action::Reopen => match self.closed.pop() {
                Some(closed) => {
                    let dir = closed.dir.as_deref().map(config::expand_home).filter(|d| d.is_dir());
                    self.open(Open { beside: Some(id), dir, title: closed.title, ..Default::default() });
                    self.save_session();
                },
                None => tab.notice("No closed tab to reopen."),
            },
            Action::NewWindow => {
                let dir = tab.directory();
                let new = self.open(Open { dir, ..Default::default() });
                self.step_aside(new, Some(id));
                self.save_session();
            },
            Action::Close => {
                if tab.may_close() {
                    self.close(id);
                }
            },
            Action::CloseWindow => {
                let ids = self.window_group(id);
                let running = ids.iter().filter_map(|id| self.tabs.get(id)).filter(|t| t.running().is_some()).count();
                if self.tabs.get_mut(&id).is_some_and(|tab| tab.may_close_window(running)) {
                    for id in ids {
                        self.close(id);
                    }
                }
            },
            Action::OpenConfig => match config::prepare_config().and_then(|path| open_in_editor(&path)) {
                Ok(()) => {},
                Err(e) => tab.notice(e),
            },
            Action::Launch(name) => match config::load_launch(&name) {
                Ok(launch) => {
                    self.launch(launch, false);
                    self.save_session();
                },
                Err(e) => tab.notice(e),
            },
            Action::Ssh(host) => {
                // Typed into a shell like a launch config's `run`, so blocks work inside it.
                let dir = tab.directory();
                self.open(Open { beside: Some(id), dir, run: vec![format!("ssh {host}")], ..Default::default() });
                self.save_session();
            },
            Action::Ask(request, question, cancel) => {
                let argv = self.config.ask.command.clone();
                let post = self.post.clone();
                let remote = tab.session.state.lock().blocks.remote().map(String::from);
                std::thread::spawn(move || {
                    let answer = ask::ask(&argv, &question, remote.as_deref(), &cancel);
                    post.send(Message::Answer(id, request, answer));
                });
            },
            Action::Copy(text) => {
                if let Some(Err(e)) = self.clipboard.as_mut().map(|c| c.set_text(text)) {
                    crate::error!("clipboard: {e}");
                }
            },
            Action::Paste => {
                match self.clipboard.as_mut().map(|c| c.get_text()) {
                    Some(Ok(text)) => tab.paste(&text),
                    _ => tab.paste_nothing(),
                }
            },
            Action::SelectTab(index) => {
                #[cfg(target_os = "macos")]
                mac::select_tab(&tab.window, index);
                #[cfg(not(target_os = "macos"))]
                let _ = index;
            },
            Action::CycleTab(forward) => {
                #[cfg(target_os = "macos")]
                mac::cycle_tab(&tab.window, forward);
                #[cfg(not(target_os = "macos"))]
                let _ = forward;
            },
        }
    }

    /// The tabs that share a tab bar with this one, this one included.
    fn window_group(&self, id: WindowId) -> Vec<WindowId> {
        #[cfg(target_os = "macos")]
        {
            let ids: Vec<WindowId> = self.order.iter().copied().filter(|id| self.tabs.contains_key(id)).collect();
            let windows: Vec<&Window> = ids.iter().map(|id| &self.tabs[id].window).collect();
            if let Some(group) = mac::groups(&windows).into_iter().find(|g| g.iter().any(|&i| ids[i] == id)) {
                return group.into_iter().map(|i| ids[i]).collect();
            }
        }
        vec![id]
    }

    /// Cmd+W, the close button and `exit` come here; shells ending because the app quits do not count.
    fn close(&mut self, id: WindowId) {
        let tab = self.tabs.remove(&id);
        let failed = tab.as_ref().is_some_and(|tab| tab.failed);
        if let Some(tab) = tab.filter(|_| !self.quitting) {
            self.closed.push(tab.saved());
        }
        self.order.retain(|w| *w != id);
        self.guard_typing();
        // Closing the last one is how you say you are done: nothing is saved then. A shell that
        // could not run (a typo in .zshrc or the config) says nothing about what you want back.
        if !failed {
            self.save_session();
        }
        if self.tabs.is_empty() {
            window::quit();
        }
    }

    /// Keeps other programs from reading the keyboard while a password is typed into the tab in use.
    fn guard_typing(&self) {
        #[cfg(target_os = "macos")]
        mac::secure_input(self.tabs.values().any(Tab::hides_typing));
    }

    /// Writes the open windows and tabs if they differ from what the file has. Called when
    /// something relevant changes, never for output. Cmd+Q does it a last time: the shells that
    /// end after that do not count.
    fn save_session(&mut self) {
        if !self.saver.active() || self.quitting {
            return;
        }
        let tabs: Vec<&Tab> = self.order.iter().filter_map(|id| self.tabs.get(id)).collect();
        let windows: Vec<&Window> = tabs.iter().map(|t| &t.window).collect();
        #[cfg(target_os = "macos")]
        let groups = mac::groups(&windows);
        #[cfg(not(target_os = "macos"))]
        let groups: Vec<Vec<usize>> = (0..windows.len()).map(|i| vec![i]).collect();
        let groups = groups.iter().map(|g| g.iter().map(|&i| tabs[i].saved()).collect()).collect();
        self.saver.update(&restore::build(groups));
    }

    fn reload_config(&mut self, id: WindowId) {
        let modified = config::modified();
        if modified == self.config_modified {
            return;
        }
        self.config_modified = modified;
        let (config, error) = Config::load();
        if let Some(error) = error {
            // Keep what works until the file is fixed.
            if let Some(tab) = self.tabs.get_mut(&id) {
                tab.notice(error);
            }
            return;
        }
        self.theme = config.theme().expect("checked when loading");
        self.config = config;
        // The attribute is only read at window creation; set it again on the open windows.
        #[cfg(target_os = "macos")]
        for tab in self.tabs.values() {
            tab.window.set_option_as_alt(mac::option_as_alt(&self.config.option_as_alt));
            mac::blend_title_bar(&tab.window, self.theme.background);
        }
        if let Some(gpu) = &mut self.renderer {
            gpu.set_font(self.config.font.clone());
            for tab in self.tabs.values_mut() {
                tab.refresh(gpu, &self.config);
            }
        }
    }
}

impl App {
    fn event(&mut self, event: Event) {
        match event {
            Event::Started => self.started(),
            Event::Wake => {
                while let Ok(message) = self.messages.try_recv() {
                    self.message(message);
                }
            },
            Event::Window(id, event) => self.window_event(id, event),
            Event::Quitting => {
                // Tabs moved between windows from the menu tell nobody.
                if !self.tabs.is_empty() {
                    self.save_session();
                }
                self.quitting = true;
            },
        }
    }

    fn started(&mut self) {
        #[cfg(target_os = "macos")]
        mac::menus();
        match self.start_launch.take() {
            Some(launch) => self.launch(launch, false),
            None => match self.plain_start.then(|| self.saver.load()).flatten() {
                Some(launch) => self.launch(launch, true),
                None => {
                    let dir = self.start_dir.take();
                    self.open(Open { dir, ..Default::default() });
                },
            },
        }
        self.save_session();
        if self.updates {
            update::look();
        }
    }

    fn message(&mut self, message: Message) {
        match message {
            Message::Session(id, Notice::Exited) => {
                if self.tabs.get_mut(&id).is_some_and(Tab::exited) {
                    self.close(id);
                }
            },
            Message::Session(_, Notice::Cwd(_)) => self.save_session(),
            Message::Session(id, Notice::Changed) => {
                if let Some(tab) = self.tabs.get_mut(&id) {
                    tab.session_changed();
                }
                self.guard_typing();
            },
            Message::Session(id, Notice::Finished(note)) => {
                if self.tabs.get_mut(&id).is_some_and(|tab| tab.finished(&note)) {
                    #[cfg(target_os = "macos")]
                    if mac::notify(&note.title, &note.body) {
                        return;
                    }
                    // No system notification (Linux, or not run from an app bundle): bounce the Dock icon.
                    if let Some(tab) = self.tabs.get(&id) {
                        tab.window.call_attention();
                    }
                }
            },
            Message::Session(id, Notice::Term(event, _)) => {
                let action = self.tabs.get_mut(&id).and_then(|tab| tab.term_event(event, &self.theme));
                if let Some(action) = action {
                    self.act(id, action);
                }
            },
            Message::Answer(id, request, result) => {
                if let Some(tab) = self.tabs.get_mut(&id) {
                    tab.answered(request, result);
                }
            },
        }
    }

    fn window_event(&mut self, id: WindowId, event: WindowEvent) {
        let (Some(tab), Some(gpu)) = (self.tabs.get_mut(&id), self.renderer.as_mut()) else { return };
        match event {
            WindowEvent::Redraw => tab.draw(gpu, &self.theme),
            WindowEvent::Key(press) => {
                if let Some(action) = tab.key(&press, &self.config, gpu) {
                    self.act(id, action);
                }
                self.guard_typing();
            },
            WindowEvent::Modifiers(mods, alt_sides) => {
                (tab.mods, tab.alt_sides) = (mods, alt_sides);
                tab.update_hover();
            },
            WindowEvent::Commit(text) => tab.ime_commit(&text),
            WindowEvent::Preedit(text) => tab.ime_preedit(text),
            WindowEvent::MouseMoved(x, y) => tab.mouse_moved(x, y),
            WindowEvent::MouseButton(button, pressed) => tab.mouse_button(button, pressed),
            WindowEvent::Wheel(by) => tab.mouse_wheel(by),
            WindowEvent::Resized(size) => tab.resized(gpu, size),
            WindowEvent::ScaleChanged => tab.refresh(gpu, &self.config),
            WindowEvent::Occluded(occluded) => tab.set_occluded(occluded),
            WindowEvent::Focused(focused) => {
                tab.set_focused(focused);
                self.guard_typing();
                if focused {
                    self.reload_config(id);
                    // Tabs dragged to another window or reordered show up as focus changes.
                    self.save_session();
                }
            },
            WindowEvent::Dropped(path) => {
                // Quote the way zsh would, so odd names are safe to run with.
                let path = path.to_string_lossy().replace('\'', r"'\''");
                tab.paste(&format!("'{path}' "));
            },
            WindowEvent::CloseRequested => self.act(id, Action::Close),
        }
    }
}

/// Opens the file in the default text editor without waiting for it.
fn open_in_editor(path: &std::path::Path) -> Result<(), String> {
    let mut command = if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg("-t");
        command
    } else {
        std::process::Command::new("xdg-open")
    };
    let mut child = command
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    // Reap it when it ends, so no zombie stays.
    std::thread::spawn(move || drop(child.wait()));
    Ok(())
}

/// Such as "0.3.0 build 27 (overnight 02e7277)". Set by scripts/bundle.sh; other builds are "dev".
pub const VERSION: &str = match option_env!("KUBBUR_VERSION") {
    Some(version) => version,
    None => concat!(env!("CARGO_PKG_VERSION"), " dev"),
};

const HINT: &str = "Welcome. Cmd+↑ picks a command, Cmd+C copies it with its output. It works over ssh too.";

const HELP: &str = "\
kubbur [DIR]             open a window, optionally in DIR
kubbur --launch NAME     open ~/.config/kubbur/launch/NAME.toml
kubbur --print-config    print the default config
kubbur --version";

fn main() {
    let fail = |message: String| -> ! {
        eprintln!("kubbur: {message}");
        std::process::exit(1);
    };
    let mut args = std::env::args().skip(1);
    let mut start_launch = None;
    let mut plain_start = true;
    // Finder starts apps in "/", which nobody means.
    let mut start_dir = std::env::current_dir().ok().filter(|d| d.parent().is_some());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return println!("{HELP}"),
            "-V" | "--version" => return println!("kubbur {}", VERSION),
            "--print-config" => return print!("{}", config::EXAMPLE),
            "--launch" => match args.next().ok_or("--launch needs a name".into()).and_then(|n| config::load_launch(&n)) {
                Ok(launch) => {
                    start_launch = Some(launch);
                    plain_start = false;
                },
                Err(e) => fail(e),
            },
            flag if flag.starts_with('-') => fail(format!("unknown option {flag}\n\n{HELP}")),
            dir => match std::fs::canonicalize(dir) {
                Ok(dir) if dir.is_dir() => {
                    start_dir = Some(dir);
                    plain_start = false;
                },
                _ => fail(format!("{dir} is not a folder")),
            },
        }
    }

    let (config, warning) = Config::load();
    // Said once: the folder is made further down and stays.
    let new_here = !config::data_dir().exists();
    let warning = warning.or(new_here.then(|| HINT.to_string()));
    let config_restore = config.restore;
    // `/update` is part of the shell integration, and installs the Mac app.
    let updates = cfg!(target_os = "macos") && config.shell.integration;
    let (post, messages) = mpsc::channel();
    let mut app = App {
        theme: config.theme().expect("checked when loading"),
        config,
        config_modified: config::modified(),
        warning,
        word_shown: None,
        update: updates.then(update::notice).flatten(),
        updates,
        start_dir,
        start_launch,
        plain_start,
        saver: Saver::new(config_restore && plain_start),
        closed: Closed::default(),
        quitting: false,
        order: Vec::new(),
        renderer: None,
        tabs: HashMap::new(),
        post: Post(post),
        messages,
        clipboard: Clipboard::new().ok(),
    };
    if let Err(e) = window::run(move |event| app.event(event)) {
        fail(e);
    }
}
