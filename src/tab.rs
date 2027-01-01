//! One terminal window. On macOS every tab is a real window that AppKit groups
//! into tab bars, which is what makes tabs draggable in and out like a browser's.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::ask;
use crate::blocks::{self, Block};
use crate::config::{self, Config, Rgb, Theme};
use crate::keys;
use crate::notify::{self, Note};
use crate::numbers;
use crate::render::{Face, Frame, Metrics, Renderer, Target};
use crate::search::{Match, Search};
use crate::session::{Session, Size, State};
use crate::term::grid::{BACKGROUND, CURSOR, Color, Column, Flags, Line, Point, Scroll};
use crate::term::select::{Selection, SelectionType, Side};
use crate::term::{CursorShape, Event as TermEvent, Term, TermMode};
use crate::tint;
use crate::window::{Key, KeyPress, Mods, MouseButton, NamedKey, Pixels, Wheel, Window};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Things a tab cannot do by itself.
pub enum Action {
    NewTab,
    Reopen,
    NewWindow,
    Close,
    /// Every tab in this window.
    CloseWindow,
    OpenConfig,
    Launch(String),
    Ssh(String),
    Ask(u64, String, Arc<AtomicBool>),
    Copy(String),
    Paste,
    SelectTab(usize),
    CycleTab(bool),
}

enum Overlay {
    Ask { input: String, reply: Reply },
    Launch { query: String, names: Vec<String>, hosts: Vec<String>, selected: usize },
    Search(Search),
    Notice(String),
}

enum Reply {
    None,
    /// Dropping it (Esc, typing on, closing the tab) stops the tool.
    Waiting(u64, #[allow(dead_code)] ask::Cancel),
    Command(String),
    Error(String),
}

#[derive(Default)]
struct Mouse {
    /// From the top left, in pixels.
    x: f64,
    y: f64,
    held: Option<MouseButton>,
    selecting: bool,
    last_click: Option<(Instant, Point)>,
    clicks: u8,
    last_report: Option<Point>,
    scroll: f64,
    /// A left press the terminal took for itself (Cmd+click, header click); its release is ours too.
    swallowed: bool,
}

impl Mouse {
    /// True if this left release belongs to a press that was not reported to the program.
    fn release_swallowed(&mut self, button: MouseButton, pressed: bool) -> bool {
        button == MouseButton::Left && !pressed && std::mem::take(&mut self.swallowed)
    }
}

pub struct Tab {
    pub window: Window,
    pub session: Session,
    target: Target,
    metrics: Metrics,
    size: Size,
    /// The cell size the PTY was last told, for its pixel size.
    pty_cell: (u16, u16),
    padding: f32,
    /// Size chosen with Cmd+plus/minus, on top of the configured one.
    zoom: f32,
    frame: Frame,
    fixed_title: Option<String>,
    /// Where the shell was started, until it reports a folder of its own.
    pub start_dir: Option<std::path::PathBuf>,
    shown_title: String,
    /// A background other than the theme's, and the host and folder it was looked up for.
    tint: Option<Rgb>,
    tint_for: Option<(Option<String>, Option<std::path::PathBuf>)>,
    /// A tick or a cross in front of the title while a slow command's end has gone unseen.
    unseen: Option<char>,
    pub mods: Mods,
    /// Which Option keys are held, left then right (only on the Mac).
    pub alt_sides: (bool, bool),
    mouse: Mouse,
    overlay: Option<Overlay>,
    asks: u64,
    selected: Option<u64>,
    sticky: Option<u64>,
    /// The link under the mouse while Cmd is held.
    hover: Option<String>,
    preedit: String,
    focused: bool,
    occluded: bool,
    close_armed: usize,
    pub opened: Instant,
    /// The shell ended as soon as it started. The tab stays, to show what it said.
    pub failed: bool,
}

/// The least a shell is ever told, also in a window dragged down to a sliver. zsh 5.9 aborts in a
/// terminal of 2 by 2, and in one of 6 columns or fewer when a longer line is edited.
pub const MIN_COLUMNS: usize = 8;
pub const MIN_ROWS: usize = 3;

/// How many cells of `cell` pixels fit in `px` between two paddings, but never fewer than `min`.
fn cells(px: u32, cell: f32, padding: f32, min: usize) -> usize {
    ((px as f32 - 2.0 * padding) / cell).floor().max(min as f32) as usize
}

pub fn grid_size(window: Pixels, m: &Metrics, padding: f32) -> Size {
    Size {
        columns: cells(window.width, m.cell_width, padding, MIN_COLUMNS),
        rows: cells(window.height, m.cell_height, padding, MIN_ROWS),
    }
}

pub fn padding(config: &Config, window: &Window) -> f32 {
    (config.window.padding as f64 * window.scale()).round() as f32
}

impl Tab {
    pub fn new(window: Window, target: Target, session: Session, metrics: Metrics, size: Size, padding: f32, title: Option<String>) -> Self {
        Self {
            window,
            session,
            target,
            metrics,
            size,
            pty_cell: (metrics.cell_width as u16, metrics.cell_height as u16),
            padding,
            zoom: 0.0,
            frame: Frame::default(),
            fixed_title: title,
            start_dir: None,
            shown_title: String::new(),
            tint: None,
            tint_for: None,
            unseen: None,
            mods: Mods::empty(),
            alt_sides: (false, false),
            mouse: Mouse::default(),
            overlay: None,
            asks: 0,
            selected: None,
            sticky: None,
            hover: None,
            preedit: String::new(),
            focused: false,
            occluded: false,
            close_armed: 0,
            opened: Instant::now(),
            failed: false,
        }
    }

    pub fn redraw(&self) {
        if !self.occluded {
            self.window.redraw();
        }
    }

    pub fn notice(&mut self, text: impl Into<String>) {
        self.overlay = Some(Overlay::Notice(text.into()));
        self.redraw();
    }

    fn cell(&self) -> (u16, u16) {
        (self.metrics.cell_width as u16, self.metrics.cell_height as u16)
    }

    // --- layout ------------------------------------------------------------

    pub fn resized(&mut self, gpu: &Renderer, size: Pixels) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        gpu.resize(&mut self.target, size.width, size.height);
        self.fit(size);
    }

    fn fit(&mut self, window: Pixels) {
        let size = grid_size(window, &self.metrics, self.padding);
        // The PTY also carries the pixel size, so a new cell size matters even if the grid is the same.
        if size != self.size || self.cell() != self.pty_cell {
            self.size = size;
            self.pty_cell = self.cell();
            self.session.resize(size, self.cell());
        }
        self.redraw();
    }

    /// Re-read everything that depends on the config or the display's scale.
    pub fn refresh(&mut self, gpu: &mut Renderer, config: &Config) {
        let points = (config.font.size + self.zoom).clamp(4.0, 100.0);
        match gpu.metrics(points, self.window.scale()) {
            Ok(metrics) => self.metrics = metrics,
            Err(e) => self.notice(e),
        }
        self.padding = padding(config, &self.window);
        self.tint_for = None;
        self.session.state.lock().notify_after = notify::threshold(config);
        self.fit(self.window.size());
    }

    // --- state from outside ------------------------------------------------

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        if focused && self.unseen.take().is_some() {
            self.update_title();
        }
        if self.session.state.lock().term.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.session.write(if focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
        }
        self.redraw();
    }

    /// A password is being typed here.
    #[cfg(target_os = "macos")]
    pub fn hides_typing(&self) -> bool {
        self.focused && self.session.hides_typing()
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        self.redraw();
    }

    pub fn session_changed(&mut self) {
        if self.occluded {
            // Nothing will draw, so acknowledge here or the next change goes unnoticed.
            self.session.acknowledge();
            self.update_title();
        }
        self.redraw();
    }

    fn update_title(&mut self) {
        let (title, _tab) = {
            let state = self.session.state.lock();
            title(&state, self.fixed_title.as_deref(), state.term.title.as_deref())
        };
        let marked = |title: String| match self.unseen {
            Some(mark) => format!("{mark} {title}"),
            None => title,
        };
        let title = marked(title);
        if title != self.shown_title {
            self.window.set_title(&title);
            #[cfg(target_os = "macos")]
            crate::mac::set_tab_title(&self.window, &marked(_tab));
            self.shown_title = title;
        }
    }

    /// The theme on the background of the machine or folder this tab is in.
    fn tinted(&mut self, theme: &Theme) -> Theme {
        let place = place(&self.session.state.lock());
        let mut theme = theme.clone();
        if self.tint_for.as_ref() != Some(&place) {
            self.tint = theme.tints.background(theme.background, place.0.as_deref(), place.1.as_deref());
            self.tint_for = Some(place);
            #[cfg(target_os = "macos")]
            crate::mac::blend_title_bar(&self.window, self.tint.unwrap_or(theme.background));
        }
        theme.background = self.tint.unwrap_or(theme.background);
        theme
    }

    /// A slow command ended. Marks the title and returns true when nobody is looking at this tab.
    pub fn finished(&mut self, note: &Note) -> bool {
        if self.focused {
            return false;
        }
        self.unseen = Some(if note.failed { '❌' } else { '✅' });
        self.update_title();
        true
    }

    pub fn term_event(&mut self, event: TermEvent, theme: &Theme) -> Option<Action> {
        match event {
            // Only from the tab being used: one in the background could swap what is about to be pasted.
            TermEvent::Copy(text) if self.focused => return Some(Action::Copy(text)),
            TermEvent::Color { index, name, end } => {
                let set = self.session.state.lock().term.colors[index];
                let [r, g, b] = set.unwrap_or_else(|| indexed(&self.tinted(theme), index));
                self.session.reply(format!("\x1b]{name};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}"));
            },
            TermEvent::PixelSize => {
                let (width, height) = self.cell();
                let (width, height) = (self.size.columns * width as usize, self.size.rows * height as usize);
                self.session.reply(format!("\x1b[4;{height};{width}t"));
            },
            TermEvent::Bell if !self.focused => {
                self.window.call_attention();
            },
            _ => {},
        }
        None
    }

    /// The shell has ended. True if the tab should close; not if it had only just opened (a mistake
    /// in .zshrc, say), when that would look like Kubbur crashing.
    pub fn exited(&mut self) -> bool {
        self.failed = self.opened.elapsed() < Duration::from_secs(2);
        if self.failed {
            let why = "\r\nThe shell ended as soon as it started. Cmd+W closes this tab, Cmd+, opens the config.\x1b[?25l";
            self.session.state.lock().advance(why.as_bytes());
            self.redraw();
        }
        !self.failed
    }

    pub fn answered(&mut self, id: u64, result: Result<String, String>) {
        if let Some(Overlay::Ask { reply, .. }) = &mut self.overlay
            && matches!(reply, Reply::Waiting(waiting, _) if *waiting == id)
        {
            *reply = match result {
                Ok(command) => Reply::Command(command),
                Err(e) => Reply::Error(e),
            };
            self.redraw();
        }
    }

    /// The program of the command running in this tab, if any.
    pub fn running(&self) -> Option<String> {
        let state = self.session.state.lock();
        state.blocks.last().filter(|b| b.is_running()).map(program_name)
    }

    /// Like `may_close` for a whole window: false, with a notice, the first time while
    /// something runs. Only this tab is armed, so a hidden tab never closes unasked later.
    pub fn may_close_window(&mut self, running: usize) -> bool {
        if running <= self.close_armed {
            return true;
        }
        let what = if running == 1 { "A command is".to_string() } else { format!("{running} commands are") };
        self.notice(format!("{what} still running in this window. Close again to end them."));
        self.close_armed = running;
        false
    }

    /// Ask once before closing on top of a running command.
    pub fn may_close(&mut self) -> bool {
        match self.running() {
            Some(name) if self.close_armed == 0 => {
                self.notice(format!("{name} is still running. Close again to end it."));
                self.close_armed = 1;
                false
            },
            _ => true,
        }
    }

    /// What a restored tab needs: its fixed title and folder.
    pub fn saved(&self) -> crate::config::LaunchTab {
        let dir = self.directory().or_else(|| self.start_dir.clone());
        crate::config::LaunchTab {
            title: self.fixed_title.clone(),
            dir: dir.map(|d| d.to_string_lossy().into_owned()),
            run: Vec::new(),
        }
    }

    pub fn directory(&self) -> Option<std::path::PathBuf> {
        self.session.state.lock().cwd.clone()
    }

    // --- keyboard ----------------------------------------------------------

    pub fn key(&mut self, press: &KeyPress, config: &Config, gpu: &mut Renderer) -> Option<Action> {
        let alt_screen = self.session.state.lock().alt_screen();
        if let Some(scroll) = scroll_key(&press.key, self.mods, alt_screen) {
            self.session.state.lock().term.scroll_display(scroll);
            self.redraw();
            return None;
        }
        if self.mods.command() {
            return self.shortcut(&press.key, config, gpu);
        }
        if self.mods.control() && press.key == Key::Named(NamedKey::Tab) {
            return Some(Action::CycleTab(!self.mods.shift()));
        }
        self.close_armed = 0;
        if let Some(Overlay::Notice(_)) = self.overlay {
            self.overlay = None;
            self.redraw();
        }
        if self.overlay.is_some() {
            return self.overlay_key(press);
        }
        if self.selected.is_some() && press.key == Key::Named(NamedKey::Escape) {
            self.selected = None;
            self.redraw();
            return None;
        }
        if let Some(back) = block_key(&press.key, self.mods).filter(|_| self.selected.is_some() && !alt_screen) {
            self.select_neighbour(back);
            return None;
        }

        let (left, right) = self.alt_sides;
        let meta = keys::alt_is_meta(&config.option_as_alt, cfg!(target_os = "macos"), left, right);
        let mode = self.session.state.lock().term.mode();
        let bytes = keys::encode(&press.key, press.text.as_deref(), self.mods, meta, mode)?;
        self.input(bytes);
        None
    }

    fn input(&mut self, bytes: Vec<u8>) {
        self.selected = None;
        {
            let mut state = self.session.state.lock();
            state.term.selection = None;
            state.term.scroll_display(Scroll::Bottom);
        }
        self.session.write(bytes);
        self.redraw();
    }

    fn shortcut(&mut self, key: &Key, config: &Config, gpu: &mut Renderer) -> Option<Action> {
        let shift = self.mods.shift();
        // Doing something else in between takes back "close again".
        if matches!(key, Key::Character(c) if !c.eq_ignore_ascii_case("w")) {
            self.close_armed = 0;
        }
        match key {
            Key::Named(NamedKey::ArrowUp) => self.select_neighbour(true),
            Key::Named(NamedKey::ArrowDown) => self.select_neighbour(false),
            Key::Named(NamedKey::Enter) if self.overlay.is_none() => self.command_to_prompt(),
            Key::Named(NamedKey::ArrowLeft) if self.mods.alt() => return Some(Action::CycleTab(false)),
            Key::Named(NamedKey::ArrowRight) if self.mods.alt() => return Some(Action::CycleTab(true)),
            // The usual macOS line-editing keys, as their readline equivalents.
            Key::Named(NamedKey::ArrowLeft) if self.overlay.is_none() => self.input(b"\x01".to_vec()),
            Key::Named(NamedKey::ArrowRight) if self.overlay.is_none() => self.input(b"\x05".to_vec()),
            Key::Named(NamedKey::Backspace) => match &mut self.overlay {
                Some(Overlay::Ask { input: text, .. } | Overlay::Launch { query: text, .. }) => {
                    text.clear();
                    self.redraw();
                },
                Some(Overlay::Search(search)) => {
                    search.query.clear();
                    self.find_again();
                },
                _ => self.input(b"\x15".to_vec()),
            },
            Key::Character(c) => match c.to_lowercase().as_str() {
                "t" if shift => return Some(Action::Reopen),
                "t" => return Some(Action::NewTab),
                "n" => return Some(Action::NewWindow),
                "w" if shift => return Some(Action::CloseWindow),
                "w" => return Some(Action::Close),
                "," => return Some(Action::OpenConfig),
                "c" => return self.copy(shift).map(Action::Copy),
                "v" => return Some(Action::Paste),
                "k" => self.clear(),
                "i" => self.toggle_ask(config),
                "f" => self.toggle_search(),
                "g" => self.search_step(!shift),
                "p" => self.toggle_launch(),
                "+" | "=" => self.set_zoom(self.zoom + 1.0, config, gpu),
                "-" => self.set_zoom(self.zoom - 1.0, config, gpu),
                "0" => self.set_zoom(0.0, config, gpu),
                digit if digit.len() == 1 && ("1"..="9").contains(&digit) => {
                    return Some(Action::SelectTab(digit.parse::<usize>().unwrap() - 1));
                },
                _ => {},
            },
            _ => {},
        }
        None
    }

    fn set_zoom(&mut self, zoom: f32, config: &Config, gpu: &mut Renderer) {
        self.zoom = zoom.clamp(4.0 - config.font.size, 60.0);
        self.refresh(gpu, config);
    }

    /// Clear scrollback and screen, keeping the current prompt.
    fn clear(&mut self) {
        let clear_screen = {
            let mut state = self.session.state.lock();
            state.term.clear_history();
            state.changes += 1;
            state.blocks.at_prompt() || state.blocks.last().is_none()
        };
        self.selected = None;
        if clear_screen {
            // Let the shell redraw its own prompt. Its "clear" scrolls the old screen into
            // history, so ask for that to be dropped as well once it arrives.
            self.session.state.lock().drop_history_on_clear();
            self.session.write(&b"\x0c"[..]);
        }
        self.redraw();
    }

    fn copy(&mut self, command: bool) -> Option<String> {
        let state = self.session.state.lock();
        if let Some(text) = state.term.selected_text().filter(|t| !t.is_empty()) {
            return Some(blocks::without_icons(&text));
        }
        let block = state.blocks.get(self.selected?)?;
        if command { block.command.clone() } else { blocks::copy_text(&state.term, block) }
    }

    pub fn paste(&mut self, text: &str) {
        let line = || text.lines().next().unwrap_or("").chars().filter(|c| !c.is_control());
        match &mut self.overlay {
            Some(Overlay::Ask { input, reply }) => {
                input.extend(line());
                *reply = Reply::None;
                self.redraw();
            },
            Some(Overlay::Launch { query, .. }) => {
                query.extend(line());
                self.redraw();
            },
            Some(Overlay::Search(search)) => {
                search.query.extend(line());
                self.find_again();
            },
            _ => {
                let mode = self.session.state.lock().term.mode();
                self.input(keys::paste(text, mode));
            },
        }
    }

    /// Cmd+V with no text to paste, such as a picture. Programs that take pictures (Claude Code)
    /// look at the clipboard themselves when they get an empty paste. Not for the shell.
    pub fn paste_nothing(&mut self) {
        let state = self.session.state.lock();
        let ask = self.overlay.is_none() && !state.blocks.at_prompt() && state.term.mode().contains(TermMode::BRACKETED_PASTE);
        drop(state);
        if ask {
            self.input(b"\x1b[200~\x1b[201~".to_vec());
        }
    }

    pub fn ime_commit(&mut self, text: &str) {
        self.preedit.clear();
        match &self.overlay {
            Some(Overlay::Ask { .. } | Overlay::Launch { .. } | Overlay::Search(_)) => self.paste(text),
            _ => self.input(text.as_bytes().to_vec()),
        }
    }

    pub fn ime_preedit(&mut self, text: String) {
        self.preedit = text;
        self.redraw();
    }

    // --- blocks ------------------------------------------------------------

    fn select_neighbour(&mut self, back: bool) {
        let mut state = self.session.state.lock();
        if state.alt_screen() {
            return;
        }
        let State { term, blocks, .. } = &mut *state;
        self.selected = blocks::neighbour(term, blocks, self.selected, back);
        term.selection = None;
        match self.selected.and_then(|id| blocks::range(term, id)) {
            Some(range) => {
                // Prefer showing the end too, but never at the cost of the command itself.
                term.scroll_to(range.end);
                term.scroll_to(range.start);
            },
            None => term.scroll_display(Scroll::Bottom),
        }
        drop(state);
        self.redraw();
    }

    /// Cmd+Enter: put the selected block's command on the prompt, never run it.
    fn command_to_prompt(&mut self) {
        let Some(id) = self.selected else { return };
        let input = {
            let state = self.session.state.lock();
            let command = state.blocks.get(id).and_then(|b| b.command.as_deref());
            prompt_input(command, state.blocks.at_prompt(), state.alt_screen(), state.term.mode())
        };
        match input {
            Ok(Some(bytes)) => self.input(bytes),
            Ok(None) => {},
            Err(why) => self.notice(why),
        }
    }

    // --- overlays ----------------------------------------------------------

    fn toggle_ask(&mut self, config: &Config) {
        self.overlay = match self.overlay {
            Some(Overlay::Ask { .. }) => None,
            _ if config.ask.command.is_empty() => {
                Some(Overlay::Notice("Ask is turned off (ask.command in config.toml).".into()))
            },
            _ => Some(Overlay::Ask { input: String::new(), reply: Reply::None }),
        };
        self.redraw();
    }

    fn toggle_search(&mut self) {
        self.overlay = match self.overlay {
            Some(Overlay::Search(_)) => None,
            _ => {
                let block = self.selected.filter(|_| !self.session.state.lock().alt_screen());
                Some(Overlay::Search(Search::new(block)))
            },
        };
        self.redraw();
    }

    /// Rows at the bottom the search bar covers.
    fn bar_rows(&self) -> i32 {
        ((2.0 * self.metrics.cell_height + 2.0 * self.padding) / self.metrics.cell_height).ceil() as i32
    }

    /// The query changed: scan from scratch, starting at the newest match.
    fn find_again(&mut self) {
        let bar = self.bar_rows();
        if let Some(Overlay::Search(search)) = &mut self.overlay {
            let mut state = self.session.state.lock();
            search.scan(&state.term, state.changes, false);
            reveal(&mut state.term, search, bar);
        }
        self.redraw();
    }

    fn search_step(&mut self, older: bool) {
        let bar = self.bar_rows();
        if let Some(Overlay::Search(search)) = &mut self.overlay {
            let mut state = self.session.state.lock();
            search.step(&state.term, state.changes, older);
            reveal(&mut state.term, search, bar);
            drop(state);
            self.redraw();
        }
    }

    fn toggle_launch(&mut self) {
        self.overlay = match self.overlay {
            Some(Overlay::Launch { .. }) => None,
            _ => match (config::launch_names(), config::ssh_hosts()) {
                (names, hosts) if names.is_empty() && hosts.is_empty() => {
                    Some(Overlay::Notice("No launch configs in ~/.config/kubbur/launch yet.".into()))
                },
                // A launch config named like a host takes its place.
                (names, mut hosts) => {
                    hosts.retain(|h| !names.contains(h));
                    Some(Overlay::Launch { query: String::new(), names, hosts, selected: 0 })
                },
            },
        };
        self.redraw();
    }

    fn overlay_key(&mut self, press: &KeyPress) -> Option<Action> {
        self.redraw();
        let key = match &press.key {
            Key::Named(key) => Some(*key),
            _ => None,
        };
        if key == Some(NamedKey::Escape) {
            self.overlay = None;
            return None;
        }
        let typed: String = match key {
            None | Some(NamedKey::Space) if !self.mods.control() => {
                press.text.as_deref().unwrap_or("").chars().filter(|c| !c.is_control()).collect()
            },
            _ => String::new(),
        };

        match self.overlay.as_mut()? {
            Overlay::Ask { input, reply } => match key {
                Some(NamedKey::Enter) => match reply {
                    Reply::Command(command) => {
                        let command = std::mem::take(command);
                        self.overlay = None;
                        let (at_prompt, alt) = {
                            let state = self.session.state.lock();
                            (state.blocks.at_prompt() || state.blocks.last().is_none(), state.alt_screen())
                        };
                        if at_prompt && !alt {
                            self.paste(&command);
                        } else {
                            self.notice("Copied. Paste it when you are back at a prompt.");
                            return Some(Action::Copy(command));
                        }
                    },
                    Reply::Waiting(..) => {},
                    _ if input.trim().is_empty() => {},
                    _ => {
                        self.asks += 1;
                        let cancel = ask::Cancel::new();
                        let flag = cancel.flag();
                        *reply = Reply::Waiting(self.asks, cancel);
                        return Some(Action::Ask(self.asks, input.trim().to_string(), flag));
                    },
                },
                Some(NamedKey::Backspace) => {
                    input.pop();
                    *reply = Reply::None;
                },
                _ if !typed.is_empty() => {
                    input.push_str(&typed);
                    *reply = Reply::None;
                },
                _ => {},
            },
            Overlay::Launch { query, names, hosts, selected } => {
                let count = listed(names, hosts, query).count();
                match key {
                    Some(NamedKey::Enter) => {
                        let (name, host) = listed(names, hosts, query).nth(*selected).map(|(n, h)| (n.clone(), h))?;
                        self.overlay = None;
                        return Some(if host { Action::Ssh(name) } else { Action::Launch(name) });
                    },
                    Some(NamedKey::ArrowDown) => *selected = (*selected + 1).min(count.saturating_sub(1)),
                    Some(NamedKey::ArrowUp) => *selected = selected.saturating_sub(1),
                    Some(NamedKey::Backspace) => {
                        query.pop();
                        *selected = 0;
                    },
                    _ => {
                        query.push_str(&typed);
                        *selected = 0;
                    },
                }
            },
            Overlay::Search(search) => match key {
                Some(NamedKey::Enter) => {
                    let older = !self.mods.shift();
                    self.search_step(older);
                },
                Some(NamedKey::Backspace) => {
                    search.query.pop();
                    self.find_again();
                },
                _ if !typed.is_empty() => {
                    search.query.push_str(&typed);
                    self.find_again();
                },
                _ => {},
            },
            Overlay::Notice(_) => {},
        }
        None
    }

    // --- mouse -------------------------------------------------------------

    /// Grid point under the mouse, and which half of the cell it is on.
    fn mouse_point(&self, offset: usize) -> (Point, Side) {
        let m = &self.metrics;
        let x = ((self.mouse.x as f32 - self.padding) / m.cell_width).max(0.0);
        let y = ((self.mouse.y as f32 - self.padding) / m.cell_height).max(0.0);
        let column = (x as usize).min(self.size.columns - 1);
        let row = (y as usize).min(self.size.rows - 1);
        let side = if x.fract() < 0.5 && x < self.size.columns as f32 { Side::Left } else { Side::Right };
        (Point::new(Line(row as i32 - offset as i32), Column(column)), side)
    }

    /// Send a mouse event to the program if it asked for them. Shift bypasses it.
    fn report(&mut self, code: u8, pressed: bool, needs: TermMode) -> bool {
        let mode = self.session.state.lock().term.mode();
        if !mode.intersects(needs) || self.mods.shift() {
            return false;
        }
        let (point, _) = self.mouse_point(0);
        let motion = code & 32 != 0;
        if motion && self.mouse.last_report == Some(point) {
            return true;
        }
        self.mouse.last_report = Some(point);
        let code = code + 8 * self.mods.alt() as u8 + 16 * self.mods.control() as u8;
        let (x, y) = (point.column.0 + 1, point.line.0 as usize + 1);
        if mode.contains(TermMode::SGR_MOUSE) {
            let end = if pressed { 'M' } else { 'm' };
            self.session.write(format!("\x1b[<{code};{x};{y}{end}"));
        } else if x <= 223 && y <= 223 {
            let code = if pressed { code } else { code | 3 };
            self.session.write(vec![0x1b, b'[', b'M', 32 + code, 32 + x as u8, 32 + y as u8]);
        }
        true
    }

    /// Shows where a click would go: the text of a link need not say.
    pub fn update_hover(&mut self) {
        let link = if self.mods.command() { self.link() } else { None };
        if link != self.hover {
            self.window.set_hand(link.is_some());
            self.hover = link;
            self.redraw();
        }
    }

    pub fn mouse_moved(&mut self, x: f64, y: f64) {
        (self.mouse.x, self.mouse.y) = (x, y);
        self.update_hover();
        if self.mouse.selecting {
            let mut state = self.session.state.lock();
            let height = self.window.size().height as f64;
            if y < 0.0 {
                state.term.scroll_display(Scroll::Delta(1));
            } else if y > height {
                state.term.scroll_display(Scroll::Delta(-1));
            }
            let (point, side) = self.mouse_point(state.term.grid().display_offset());
            if let Some(selection) = &mut state.term.selection {
                selection.update(point, side);
            }
            drop(state);
            self.redraw();
            return;
        }
        match self.mouse.held {
            Some(button) => {
                self.report(32 + button_code(button), true, TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
            },
            None => {
                self.report(32 + 3, true, TermMode::MOUSE_MOTION);
            },
        }
    }

    pub fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        self.mouse.held = pressed.then_some(button);
        if self.mouse.release_swallowed(button, pressed) {
            return;
        }
        if pressed && button == MouseButton::Left {
            if self.mods.command() {
                self.mouse.swallowed = true;
                self.mouse.held = None;
                return self.open_link();
            }
            let in_header = self.mouse.y < (self.padding + self.metrics.cell_height) as f64;
            if let Some(id) = self.sticky.filter(|_| in_header) {
                self.mouse.swallowed = true;
                self.selected = Some(id);
                let mut state = self.session.state.lock();
                if let Some(range) = blocks::range(&state.term, id) {
                    state.term.scroll_to(range.start);
                }
                drop(state);
                return self.redraw();
            }
        }
        if !self.mouse.selecting && self.report(button_code(button), pressed, TermMode::MOUSE_MODE) {
            return;
        }
        if button != MouseButton::Left {
            return;
        }

        let mut state = self.session.state.lock();
        let (point, side) = self.mouse_point(state.term.grid().display_offset());
        if pressed {
            let again = self.mouse.last_click.is_some_and(|(at, p)| at.elapsed() < DOUBLE_CLICK && p == point);
            self.mouse.clicks = if again { self.mouse.clicks % 3 + 1 } else { 1 };
            self.mouse.last_click = Some((Instant::now(), point));
            self.mouse.selecting = true;
            let kind = match self.mouse.clicks {
                1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            state.term.selection = Some(Selection::new(kind, point, side));
        } else if !std::mem::take(&mut self.mouse.selecting) {
            return;
        } else if state.term.selection.as_ref().is_none_or(|s| s.is_empty()) {
            // A plain click moves the cursor in the line being typed, or picks the block under it;
            // clicking that again lets go.
            state.term.selection = None;
            let free = matches!(self.overlay, None | Some(Overlay::Notice(_)));
            if self.mouse.clicks == 1 && free && self.mods.is_empty()
                && let Some(keys) = state.move_cursor(point)
            {
                self.session.write(keys);
            }
            let clicked = blocks::block_at(&state.term, point.line)
                .filter(|id| state.blocks.get(*id).is_some_and(|b| b.command.is_some()));
            self.selected = clicked.filter(|id| self.selected != Some(*id) && !state.alt_screen());
        } else {
            self.selected = None;
        }
        drop(state);
        self.redraw();
    }

    pub fn mouse_wheel(&mut self, by: Wheel) {
        let delta = match by {
            Wheel::Lines(y) => y * 3.0,
            Wheel::Pixels(y) => y / self.metrics.cell_height as f64,
        };
        let lines = wheel_lines(&mut self.mouse.scroll, delta);
        if lines == 0 {
            return;
        }
        let mode = self.session.state.lock().term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !self.mods.shift() {
            for _ in 0..lines.abs() {
                self.report(if lines > 0 { 64 } else { 65 }, true, TermMode::MOUSE_MODE);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !self.mods.shift() {
            let arrow: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.session.write(arrow.repeat(lines.unsigned_abs() as usize));
        } else {
            self.session.state.lock().term.scroll_display(Scroll::Delta(lines));
            self.redraw();
        }
    }

    /// The web address under the mouse.
    fn link(&self) -> Option<String> {
        let state = self.session.state.lock();
        let term = &state.term;
        let (point, _) = self.mouse_point(term.grid().display_offset());
        let cell = &term.grid()[point];
        let explicit = cell
            .link()
            .filter(|link| link.starts_with("https://") || link.starts_with("http://"))
            .map(String::from);
        explicit.or_else(|| {
            let wraps = |l: Line| term.grid()[l].wraps();
            let (mut first, mut end) = (point.line, point.line);
            while first > term.topmost_line() && wraps(first - 1) {
                first -= 1;
            }
            while end < term.bottommost_line() && wraps(end) {
                end += 1;
            }
            // Without what is below a line number where the address goes on in the next row.
            let (at, text): (Vec<Point>, Vec<char>) = (first.0..=end.0)
                .flat_map(|l| (0..self.size.columns).map(move |c| Point::new(Line(l), Column(c))))
                .map(|p| (p, term.grid()[p].c))
                .filter(|(_, c)| numbers::shown(*c).is_none() || *c == numbers::TAB)
                .unzip();
            url_at(&text, at.binary_search(&point).ok()?)
        })
    }

    fn open_link(&self) {
        if let Some(url) = self.link() {
            let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
            if let Ok(mut child) = std::process::Command::new(opener).arg(url).spawn() {
                std::thread::spawn(move || child.wait());
            }
        }
    }

    // --- drawing -----------------------------------------------------------

    pub fn draw(&mut self, gpu: &mut Renderer, theme: &Theme) {
        if self.occluded {
            return;
        }
        self.session.acknowledge();
        self.update_title();
        let theme = &self.tinted(theme);
        self.build(gpu, theme);
        for grow in [false, true, true] {
            if !gpu.recover_atlas(grow) {
                break;
            }
            self.build(gpu, theme);
        }
        if !gpu.present(&mut self.target, &self.frame) {
            self.window.redraw();
        }
    }

    fn build(&mut self, gpu: &mut Renderer, theme: &Theme) {
        let mut frame = std::mem::take(&mut self.frame);
        frame.clear();
        let shared = self.session.state.clone();
        // Asked before taking the lock: the window system can be slow to answer.
        let size = self.window.size();
        let state = shared.lock();
        self.refresh_search(&state);
        self.draw_grid(gpu, theme, &mut frame, &state, size);
        drop(state);
        self.draw_overlay(gpu, theme, &mut frame);
        self.frame = frame;
    }

    /// Rescan after new output, but not more often than `RESCAN`.
    fn refresh_search(&mut self, state: &State) {
        let Some(Overlay::Search(search)) = &mut self.overlay else { return };
        if !search.stale(state.changes) {
            return;
        }
        let wait = search.wait();
        if wait.is_zero() {
            search.scan(&state.term, state.changes, true);
        } else if !search.waiting {
            search.waiting = true;
            self.window.redraw_after(wait);
        }
    }

    fn draw_grid(&mut self, gpu: &mut Renderer, theme: &Theme, frame: &mut Frame, state: &State, size: Pixels) {
        let m = self.metrics;
        let (cw, ch, pad) = (m.cell_width, m.cell_height, self.padding);
        let width = size.width as f32;
        let term = &state.term;
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let (rows, columns) = (grid.screen_lines(), grid.columns());
        let row_y = |row: usize| pad + row as f32 * ch;

        // Which block each visible row belongs to, and where blocks begin.
        let show_blocks = !state.alt_screen() && state.blocks.last().is_some();
        let mut starts: Vec<(usize, &Block)> = Vec::new();
        self.sticky = None;
        if show_blocks {
            let mut current = blocks::block_at(term, Line(-offset - 1).max(term.topmost_line()));
            for row in 0..rows {
                let tag = blocks::row_tag(term, Line(row as i32 - offset));
                if tag.is_some() && tag != current {
                    current = tag;
                    if let Some(block) = tag.and_then(|id| state.blocks.get(id)) {
                        starts.push((row, block));
                    }
                }
                let Some(block) = current.and_then(|id| state.blocks.get(id)) else { continue };
                if row == 0 && offset > 0 && tag.is_none() && block.command.is_some() {
                    self.sticky = Some(block.id);
                }
                let y = row_y(row);
                if self.selected == Some(block.id) {
                    frame.rect(0.0, y, width, ch, theme.accent, 0.12);
                    frame.rect(0.0, y, (pad * 0.3).max(2.0), ch, theme.accent, 1.0);
                } else if block.failed() {
                    frame.rect(0.0, y, (pad * 0.3).max(2.0), ch, theme.ansi[1], 0.8);
                }
            }
            for (row, _) in starts.iter().filter(|(row, _)| *row > 0) {
                frame.rect(0.0, row_y(*row) - 1.0, width, 1.0, theme.foreground, 0.13);
            }
        }

        // Search hits that are on screen, as (row, first column, last column, current).
        let mut hits: Vec<(usize, usize, usize, bool)> = Vec::new();
        if let Some(Overlay::Search(search)) = &self.overlay {
            let (first, last) = (Line(-offset), Line(rows as i32 - 1 - offset));
            for (hit, current) in search.visible(grid.history_size(), first, last) {
                for l in hit.start.line.0.max(first.0)..=hit.end.line.0.min(last.0) {
                    let (from, to) = hit_columns(&hit, l, columns);
                    hits.push(((l + offset) as usize, from, to, current));
                }
            }
        }

        let (cursor, cursor_shape) = term.cursor();
        let cursor_row = (cursor.line.0 + offset) as usize;
        let cursor_shape = cursor_shape.filter(|_| cursor_row < rows);
        let hollow = !self.focused || matches!(self.overlay, Some(Overlay::Ask { .. } | Overlay::Launch { .. } | Overlay::Search(_)));
        let selection = term.selection.as_ref().and_then(|s| s.range(term));
        let color = |c: Color| match c {
            Color::Rgb(rgb) => rgb,
            Color::Index(i) => term.colors[i as usize].unwrap_or_else(|| indexed(theme, i as usize)),
        };
        // The theme's, or what a program set with OSC 11.
        let default_bg = color(Color::GROUND);
        frame.background = default_bg;

        // Backgrounds first, in runs, so glyphs may overhang their cell.
        let mut styles = Vec::with_capacity(rows * columns);
        for row in 0..rows {
            let line = Line(row as i32 - offset);
            let mut run: Option<(usize, Rgb)> = None;
            for column in 0..columns {
                let point = Point::new(line, Column(column));
                let cell = &grid[point];
                let (mut fg, mut bg) = (color(cell.fg), color(cell.bg));
                if cell.flags.contains(Flags::DIM) {
                    fg = mix(fg, bg, 0.4);
                }
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if selection.is_some_and(|s| s.contains(point)) {
                    bg = theme.selection;
                }
                styles.push(fg);
                // The window is already filled with the default background.
                let bg = (bg != default_bg).then_some(bg);
                if run.map(|(_, c)| c) != bg {
                    if let Some((from, c)) = run {
                        frame.rect(pad + from as f32 * cw, row_y(row), (column - from) as f32 * cw, ch, c, 1.0);
                    }
                    run = bg.map(|c| (column, c));
                }
            }
            if let Some((from, c)) = run {
                frame.rect(pad + from as f32 * cw, row_y(row), (columns - from) as f32 * cw, ch, c, 1.0);
            }
        }

        for (row, from, to, current) in hits {
            let (color, alpha) = if current { (theme.ansi[3], 0.7) } else { (theme.accent, 0.3) };
            frame.rect(pad + from as f32 * cw, row_y(row), (to + 1 - from) as f32 * cw, ch, color, alpha);
        }

        let cursor_x = pad + cursor.column.0 as f32 * cw;
        let cursor_wide = cursor_row < rows && grid[cursor].flags.contains(Flags::WIDE_CHAR);
        let cursor_w = if cursor_wide { 2.0 * cw } else { cw };
        let cursor_color = term.colors[CURSOR].unwrap_or(theme.cursor);
        if let Some(shape) = cursor_shape {
            let (x, y, line) = (cursor_x, row_y(cursor_row), m.stroke.max(2.0));
            let mut part = |x, y, w, h| frame.rect(x, y, w, h, cursor_color, 1.0);
            match shape {
                _ if hollow => {
                    part(x, y, cursor_w, m.stroke);
                    part(x, y + ch - m.stroke, cursor_w, m.stroke);
                    part(x, y, m.stroke, ch);
                    part(x + cursor_w - m.stroke, y, m.stroke, ch);
                },
                CursorShape::Block => part(x, y, cursor_w, ch),
                CursorShape::Underline => part(x, y + ch - line, cursor_w, line),
                CursorShape::Beam => part(x, y, line, ch),
            }
        }

        for row in 0..rows {
            let line = Line(row as i32 - offset);
            for column in 0..columns {
                let cell = &grid[line][Column(column)];
                let flags = cell.flags;
                if flags.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let decorated = flags.intersects(Flags::UNDERLINE | Flags::STRIKEOUT);
                if cell.c == ' ' && !decorated {
                    continue;
                }
                let mut fg = styles[row * columns + column];
                if cursor_shape == Some(CursorShape::Block) && !hollow && cursor == Point::new(line, Column(column)) {
                    fg = theme.background;
                }
                let number = numbers::shown(cell.c);
                if number.is_some() {
                    fg = mix(theme.foreground, default_bg, 0.6);
                }
                let (x, y) = (pad + column as f32 * cw, row_y(row));
                let face = Face { bold: flags.contains(Flags::BOLD), italic: flags.contains(Flags::ITALIC) };
                if cell.c != '\t' {
                    gpu.glyph(frame, &m, x, y, number.unwrap_or(cell.c), face, fg, 1.0);
                }
                for c in cell.marks().iter().filter(|c| !matches!(c, '\u{fe0e}' | '\u{fe0f}' | '\u{200d}')) {
                    gpu.mark(frame, &m, x, y, *c, face, fg, 1.0);
                }
                if decorated {
                    let w = if flags.contains(Flags::WIDE_CHAR) { 2.0 * cw } else { cw };
                    if flags.intersects(Flags::UNDERLINE) {
                        gpu.underline(frame, &m, x, y, w, cell.underline().map_or(fg, color));
                    }
                    if flags.contains(Flags::STRIKEOUT) {
                        gpu.strikeout(frame, &m, x, y, w, fg);
                    }
                }
            }
        }

        // Exit status and duration, right-aligned where the prompt leaves room.
        for (row, block) in &starts {
            let Some(note) = annotation(block, self.selected == Some(block.id)) else { continue };
            let from = columns.saturating_sub(note.chars().count());
            let line = &grid[Line(*row as i32 - offset)];
            if (from.saturating_sub(1)..columns).all(|c| line[Column(c)].c == ' ') {
                let shade = if block.failed() { theme.ansi[1] } else { mix(theme.foreground, theme.background, 0.5) };
                gpu.text(frame, &m, pad + from as f32 * cw, row_y(*row), &note, columns, shade);
            }
        }

        // Scrolled into long output: pin its command to the top.
        if let Some(command) = self.sticky.and_then(|id| state.blocks.get(id)).and_then(|b| b.command.as_deref()) {
            let height = pad + ch;
            frame.rect(0.0, 0.0, width, height, mix(theme.background, theme.foreground, 0.08), 1.0);
            frame.rect(0.0, height, width, 1.0, theme.foreground, 0.2);
            let y = (pad / 2.0).round();
            let used = gpu.text(frame, &m, pad, y, "> ", columns, theme.accent);
            let first = command.lines().next().unwrap_or("");
            gpu.text(frame, &m, pad + used as f32 * cw, y, first, columns - used, theme.foreground);
        }

        let history = grid.history_size();
        if offset > 0 && history > 0 {
            let height = size.height as f32;
            let total = (history + rows) as f32;
            let thumb = (height * rows as f32 / total).max(ch);
            let top = (height - thumb) * (1.0 - offset as f32 / history as f32);
            let w = (pad * 0.4).max(3.0);
            frame.rect(width - w, top, w, thumb, theme.foreground, 0.35);
        }

        if !self.preedit.is_empty() && cursor_row < rows && self.overlay.is_none() {
            let y = row_y(cursor_row);
            let room = columns - cursor.column.0;
            let w = self.preedit.chars().count().min(room) as f32 * cw;
            frame.rect(cursor_x, y, w, ch, theme.background, 1.0);
            gpu.text(frame, &m, cursor_x, y, &self.preedit, room, theme.foreground);
            gpu.underline(frame, &m, cursor_x, y, w, theme.accent);
        }
        if self.focused && cursor_row < rows {
            self.window.set_input_area(cursor_x as f64, row_y(cursor_row) as f64, cw as f64, ch as f64);
        }
    }

    fn draw_overlay(&self, gpu: &mut Renderer, theme: &Theme, frame: &mut Frame) {
        let columns = self.size.columns;
        // Two lines of a link are plenty to see where it goes.
        let hover = self.hover.as_ref().map(|link| Overlay::Notice(link.chars().take(2 * columns).collect()));
        let Some(overlay) = self.overlay.as_ref().or(hover.as_ref()) else { return };
        let dim = mix(theme.foreground, theme.background, 0.45);
        // Each line is a list of coloured pieces; the caret follows the first line's last piece.
        let mut lines: Vec<Vec<(String, Rgb)>> = Vec::new();
        let mut caret = false;
        match overlay {
            Overlay::Notice(text) => {
                lines.extend(wrap(text, columns).into_iter().map(|l| vec![(l, theme.foreground)]));
            },
            Overlay::Ask { input, reply } => {
                caret = true;
                let label = "How do I ";
                let shown = tail(&format!("{input}{}", self.preedit), columns.saturating_sub(label.len() + 1));
                lines.push(vec![(label.into(), theme.accent), (shown, theme.foreground)]);
                match reply {
                    Reply::None => lines.push(vec![("enter ask   esc close".into(), dim)]),
                    Reply::Waiting(..) => lines.push(vec![("thinking...".into(), dim)]),
                    Reply::Command(command) => {
                        lines.extend(wrap(command, columns).into_iter().map(|l| vec![(l, theme.ansi[10])]));
                        lines.push(vec![("enter put on prompt   esc close".into(), dim)]);
                    },
                    Reply::Error(e) => lines.extend(wrap(e, columns).into_iter().map(|l| vec![(l, theme.ansi[1])])),
                }
            },
            Overlay::Launch { query, names, hosts, selected } => {
                caret = true;
                lines.push(vec![("Launch ".into(), theme.accent), (tail(query, columns / 2), theme.foreground)]);
                let visible = self.size.rows.saturating_sub(3).clamp(1, 8);
                let skip = selected.saturating_sub(visible - 1);
                for (i, (name, host)) in listed(names, hosts, query).enumerate().skip(skip).take(visible) {
                    let (mark, color) = if i == *selected { ('>', theme.foreground) } else { (' ', dim) };
                    let mut line = vec![(format!("{mark} {name}"), color)];
                    // Hosts come after the configs, with a dim tag.
                    if host {
                        line.push(("  ssh".into(), dim));
                    }
                    lines.push(line);
                }
            },
            Overlay::Search(search) => {
                caret = true;
                let shown = tail(&format!("{}{}", search.query, self.preedit), columns.saturating_sub(6));
                lines.push(vec![("Find ".into(), theme.accent), (shown, theme.foreground)]);
                let label = search.label();
                let colour = if search.is_empty() { theme.ansi[1] } else { theme.foreground };
                let scope = if search.block.is_some() { "in selected block   " } else { "" };
                let gap = if label.is_empty() { "" } else { "   " };
                let hint = format!("{gap}{scope}enter older   shift+enter newer   esc close");
                lines.push(vec![(label, colour), (hint, dim)]);
            },
        }

        let m = self.metrics;
        let window = self.window.size();
        let (width, height) = (window.width as f32, window.height as f32);
        let panel = lines.len() as f32 * m.cell_height + 2.0 * self.padding;
        let top = height - panel;
        frame.rect(0.0, top, width, panel, mix(theme.background, theme.foreground, 0.08), 1.0);
        frame.rect(0.0, top, width, m.stroke, theme.accent, 1.0);
        for (i, line) in lines.iter().enumerate() {
            let y = top + self.padding + i as f32 * m.cell_height;
            let mut column = 0;
            for (text, color) in line {
                let x = self.padding + column as f32 * m.cell_width;
                column += gpu.text(frame, &m, x, y, text, columns.saturating_sub(column), *color);
            }
            if caret && i == 0 {
                let x = self.padding + column as f32 * m.cell_width;
                frame.rect(x, y, m.stroke.max(2.0), m.cell_height, theme.cursor, 1.0);
            }
        }
    }
}

/// Scroll so the current match is on screen, clear of the pinned header and the search bar.
fn reveal(term: &mut Term, search: &Search, bar: i32) {
    let Some(hit) = search.current(term.grid().history_size()) else { return };
    let offset = term.grid().display_offset() as i32;
    let (top, bottom) = (1, term.screen_lines() as i32 - 1 - bar);
    if bottom >= top && !(top..=bottom).contains(&(hit.start.line.0 + offset)) {
        let want = (top + bottom) / 2 - hit.start.line.0;
        term.scroll_display(Scroll::Delta(want - offset));
    }
}

fn matching<'a>(names: &'a [String], query: &str) -> impl Iterator<Item = &'a String> {
    let query = query.to_lowercase();
    names.iter().filter(move |n| n.to_lowercase().contains(&query))
}

/// Launch configs, then ssh hosts, that match the query.
fn listed<'a>(names: &'a [String], hosts: &'a [String], query: &str) -> impl Iterator<Item = (&'a String, bool)> {
    matching(names, query).map(|n| (n, false)).chain(matching(hosts, query).map(|h| (h, true)))
}

/// First and last column of a match on one of its lines. The grid may have been resized
/// since the scan (the rescan can wait up to 250 ms), so the columns are kept inside it.
fn hit_columns(hit: &Match, line: i32, columns: usize) -> (usize, usize) {
    let last = columns - 1;
    let from = if line == hit.start.line.0 { hit.start.column.0 } else { 0 };
    let to = if line == hit.end.line.0 { hit.end.column.0 } else { last };
    (from.min(last), to.min(last))
}

/// Whole lines to scroll for a wheel delta, keeping the fraction in `rest`. A delta that is
/// not a number counts for nothing (it would poison `rest` for good), and one event never
/// scrolls more than 1000 lines, which is also how often a program is sent a wheel report.
fn wheel_lines(rest: &mut f64, delta: f64) -> i32 {
    if delta.is_finite() {
        *rest += delta;
    }
    let lines = rest.trunc().clamp(-1000.0, 1000.0);
    *rest = rest.fract();
    lines as i32
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        _ => 0,
    }
}

/// Keys that scroll the view: Shift+PageUp/PageDown a screen, Cmd+Home/End to the ends.
/// The alternate screen has no scrollback, so there they are left to the program (or to nothing).
fn scroll_key(key: &Key, mods: Mods, alt_screen: bool) -> Option<Scroll> {
    if alt_screen {
        return None;
    }
    match key {
        Key::Named(NamedKey::PageUp) if mods == Mods::SHIFT => Some(Scroll::PageUp),
        Key::Named(NamedKey::PageDown) if mods == Mods::SHIFT => Some(Scroll::PageDown),
        Key::Named(NamedKey::Home) if mods == Mods::SUPER => Some(Scroll::Top),
        Key::Named(NamedKey::End) if mods == Mods::SUPER => Some(Scroll::Bottom),
        _ => None,
    }
}

/// Up and Down alone, which go to the block above (true) or below while one is selected.
fn block_key(key: &Key, mods: Mods) -> Option<bool> {
    match key {
        Key::Named(NamedKey::ArrowUp) if mods.is_empty() => Some(true),
        Key::Named(NamedKey::ArrowDown) if mods.is_empty() => Some(false),
        _ => None,
    }
}

/// What Cmd+Enter types: the command as a paste, nothing if there is no prompt to put it on,
/// or why it was not put there.
fn prompt_input(command: Option<&str>, at_prompt: bool, alt: bool, mode: TermMode) -> Result<Option<Vec<u8>>, &'static str> {
    let Some(command) = command.filter(|c| at_prompt && !alt && !c.is_empty()) else { return Ok(None) };
    // Without bracketed paste every line feed would run a line.
    if !mode.contains(TermMode::BRACKETED_PASTE) && command.chars().any(char::is_control) {
        return Err("Not put on the prompt: it has several lines and this program has no bracketed paste.");
    }
    Ok(Some(keys::paste(command, mode)))
}

fn program_name(block: &Block) -> String {
    let command = block.command.as_deref().unwrap_or("");
    // Skip leading VAR=value words.
    let word = command.split_whitespace().find(|w| !w.contains('=')).unwrap_or("command");
    word.rsplit('/').next().unwrap_or(word).to_string()
}

/// The machine a tab is connected to, if any, and the folder it is in on this one.
pub fn place(state: &State) -> (Option<String>, Option<std::path::PathBuf>) {
    let running = state.blocks.last().filter(|b| b.is_running());
    // From inside one machine on to the next, the last one counts.
    let host = [running, state.blocks.parent()].into_iter().flatten().find_map(|b| tint::host(b.command.as_deref()?));
    (host.map(String::from), state.cwd.clone())
}

/// The window's title, and the shorter one for its tab.
fn title(state: &State, fixed: Option<&str>, program: Option<&str>) -> (String, String) {
    let same = |title: String| (title.clone(), title);
    let place = state.cwd.as_ref().map(|dir| match dir.strip_prefix(config::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    });
    let running = state.blocks.last().filter(|b| b.is_running()).and_then(|b| b.command.as_deref());
    // Inside ssh, the session itself names the tab whether or not something is running in it.
    let session = state.blocks.parent().map(|b| b.command.clone().unwrap_or_default());
    let icon = running.or(session.as_deref()).map(notify::icon);
    if let Some(title) = fixed {
        return same(icon.map_or(title.to_string(), |icon| format!("{icon} {title}")));
    }
    if let Some(title) = program.filter(|title| icon.is_some() && !title.trim().is_empty()) {
        return same(title.to_string());
    }
    let place = session.as_ref().or(place.as_ref());
    match (running, icon, place) {
        (Some(command), Some(icon), _) => {
            let what = format!("{icon} {}", notify::subject(command.trim_start().trim_start_matches("sudo ")));
            (place.map_or(what.clone(), |place| format!("{what} - {place}")), what)
        },
        (None, Some(icon), Some(session)) => same(format!("{icon} {session}")),
        (_, _, Some(place)) => {
            let name = place.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("/");
            (format!("📁 kubbur - {place}"), format!("📁 {name}"))
        },
        _ => same(program.unwrap_or("Kubbur").to_string()),
    }
}

fn annotation(block: &Block, selected: bool) -> Option<String> {
    let duration = block.duration?;
    let mut parts = Vec::new();
    if let Some(code) = block.exit.filter(|c| *c != 0) {
        parts.push(format!("exit {code}"));
    }
    if selected || duration >= Duration::from_secs(1) {
        parts.push(format_duration(duration));
    }
    (!parts.is_empty()).then(|| parts.join("  "))
}

pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0 => format!("{}ms", d.as_millis()),
        // Cut off, not rounded: 59.96 would be "60.0s".
        1..60 => format!("{s}.{}s", d.subsec_millis() / 100),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

fn wrap(text: &str, columns: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    chars.chunks(columns.max(1)).map(|c| c.iter().collect()).collect()
}

fn tail(text: &str, columns: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(columns)).collect()
}

/// The http(s) URL covering position `at`, if any.
fn url_at(text: &[char], at: usize) -> Option<String> {
    let stop = |c: char| c.is_whitespace() || c == numbers::TAB || c.is_control() || "<>\"'`{}|\\^".contains(c);
    if stop(*text.get(at)?) {
        return None;
    }
    let from = text[..at].iter().rposition(|c| stop(*c)).map_or(0, |i| i + 1);
    let to = text[at..].iter().position(|c| stop(*c)).map_or(text.len(), |i| at + i);
    let word: String = text[from..to].iter().collect();
    // The URL may start mid-word, as in "(https://…" or "url=https://…".
    // The leftmost scheme, so a URL inside another one's query stays part of it.
    let (index, _) = ["https://", "http://"].iter().filter_map(|s| word.match_indices(s).next()).min()?;
    let mut url = &word[index..];
    loop {
        let unbalanced = url.ends_with(')') && url.matches(')').count() > url.matches('(').count();
        if unbalanced || url.ends_with(['.', ',', ';', ':', '!', '?', ']']) {
            url = &url[..url.len() - 1];
        } else {
            break;
        }
    }
    let start = from + word[..index].chars().count();
    (start..start + url.chars().count()).contains(&at).then(|| url.to_string())
}

pub fn mix(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * amount).round() as u8)
}

/// Terminal colour numbers: 16 ANSI, a 6x6x6 cube, 24 greys, then the named extras.
fn indexed(theme: &Theme, index: usize) -> Rgb {
    match index {
        0..16 => theme.ansi[index],
        16..232 => {
            let level = |v: usize| if v == 0 { 0 } else { (55 + 40 * v) as u8 };
            let i = index - 16;
            [level(i / 36), level(i / 6 % 6), level(i % 6)]
        },
        232..=255 => [(8 + 10 * (index - 232)) as u8; 3],
        BACKGROUND => theme.background,
        CURSOR => theme.cursor,
        _ => theme.foreground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_up_and_down_go_between_blocks() {
        let (up, down) = (Key::Named(NamedKey::ArrowUp), Key::Named(NamedKey::ArrowDown));
        assert_eq!(block_key(&up, Mods::empty()), Some(true));
        assert_eq!(block_key(&down, Mods::empty()), Some(false));
        assert_eq!(block_key(&up, Mods::SHIFT), None);
        assert_eq!(block_key(&Key::Named(NamedKey::ArrowLeft), Mods::empty()), None);
    }

    #[test]
    fn finds_urls() {
        let find = |text: &str, needle: &str| {
            let chars: Vec<char> = text.chars().collect();
            let at = text[..text.find(needle).unwrap()].chars().count();
            url_at(&chars, at)
        };
        let text = "þetta (https://a.is/x_(y)?q=1), done http://b.is.";
        assert_eq!(find(text, "a.is").as_deref(), Some("https://a.is/x_(y)?q=1"));
        assert_eq!(find(text, "b.is").as_deref(), Some("http://b.is"));
        assert_eq!(find(text, "done"), None);
        assert_eq!(find("see ftp://x", "ftp"), None);
        let nested = "go https://a.com/cb?r=https://b.com/x now";
        let whole = Some("https://a.com/cb?r=https://b.com/x");
        assert_eq!(find(nested, "a.com").as_deref(), whole);
        assert_eq!(find(nested, "b.com").as_deref(), whole);
        assert_eq!(find("(https://web.archive.org/web/1/http://c.is)", "c.is").as_deref(), Some("https://web.archive.org/web/1/http://c.is"));
    }

    #[test]
    fn swallowed_press_swallows_release() {
        let mut mouse = Mouse::default();
        assert!(!mouse.release_swallowed(MouseButton::Left, false));
        mouse.swallowed = true;
        assert!(!mouse.release_swallowed(MouseButton::Right, false));
        assert!(!mouse.release_swallowed(MouseButton::Left, true));
        assert!(mouse.release_swallowed(MouseButton::Left, false));
        assert!(!mouse.release_swallowed(MouseButton::Left, false));
    }

    #[test]
    fn cmd_enter_puts_a_command_on_the_prompt() {
        let paste = TermMode::BRACKETED_PASTE;
        let input = |command, at_prompt, alt, mode| prompt_input(command, at_prompt, alt, mode);
        assert_eq!(input(Some("ls -l"), true, false, paste), Ok(Some(b"\x1b[200~ls -l\x1b[201~".to_vec())));
        assert_eq!(input(Some("ls -l"), true, false, TermMode::empty()), Ok(Some(b"ls -l".to_vec())));
        // A multi-line command goes in as one paste, never line by line.
        assert_eq!(input(Some("a \\\n b"), true, false, paste), Ok(Some(b"\x1b[200~a \\\n b\x1b[201~".to_vec())));
        assert!(input(Some("a\nb"), true, false, TermMode::empty()).is_err());
        // Nothing to do without a command, at a running command or in a full-screen program.
        assert_eq!(input(None, true, false, paste), Ok(None));
        assert_eq!(input(Some("ls"), false, false, paste), Ok(None));
        assert_eq!(input(Some("ls"), true, true, paste), Ok(None));
    }

    #[test]
    fn the_list_has_launch_configs_first_then_hosts() {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (names, hosts) = (strings(&["work", "Pi-launch"]), strings(&["nas", "pi"]));
        let all: Vec<_> = listed(&names, &hosts, "").map(|(n, h)| (n.as_str(), h)).collect();
        assert_eq!(all, [("work", false), ("Pi-launch", false), ("nas", true), ("pi", true)]);
        let some: Vec<_> = listed(&names, &hosts, "PI").map(|(n, h)| (n.as_str(), h)).collect();
        assert_eq!(some, [("Pi-launch", false), ("pi", true)]);
    }

    #[test]
    fn scrolling_keys() {
        let key = |named, mods, alt| scroll_key(&Key::Named(named), mods, alt);
        let (shift, cmd) = (Mods::SHIFT, Mods::SUPER);
        assert!(matches!(key(NamedKey::PageUp, shift, false), Some(Scroll::PageUp)));
        assert!(matches!(key(NamedKey::PageDown, shift, false), Some(Scroll::PageDown)));
        assert!(matches!(key(NamedKey::Home, cmd, false), Some(Scroll::Top)));
        assert!(matches!(key(NamedKey::End, cmd, false), Some(Scroll::Bottom)));
        // Plain PageUp is for the program, and so is everything in the alternate screen.
        assert!(key(NamedKey::PageUp, Mods::empty(), false).is_none());
        assert!(key(NamedKey::Home, shift, false).is_none());
        assert!(key(NamedKey::PageUp, shift, true).is_none());
        assert!(key(NamedKey::End, cmd, true).is_none());
    }

    #[test]
    fn wheel_deltas_that_are_not_numbers_do_no_harm() {
        let mut rest = 0.0;
        assert_eq!(wheel_lines(&mut rest, 1.5), 1);
        assert_eq!(wheel_lines(&mut rest, 0.5), 1);
        assert_eq!(wheel_lines(&mut rest, -2.25), -2);
        assert_eq!(wheel_lines(&mut rest, f64::NAN), 0);
        assert_eq!(wheel_lines(&mut rest, 3.0), 2);
        assert_eq!(wheel_lines(&mut rest, f64::INFINITY), 0);
        assert_eq!(wheel_lines(&mut rest, 1e300), 1000);
        assert_eq!(wheel_lines(&mut rest, -1e300), -1000);
        assert_eq!(wheel_lines(&mut rest, 1.0), 1);
    }

    #[test]
    fn a_stale_match_stays_inside_a_narrower_grid() {
        let at = |line, column| Point::new(Line(line), Column(column));
        // Found when the grid was 120 wide, drawn after it shrank to 40.
        let wrapped = Match { start: at(3, 100), end: at(4, 5) };
        assert_eq!(hit_columns(&wrapped, 3, 40), (39, 39));
        assert_eq!(hit_columns(&wrapped, 4, 40), (0, 5));
        let one_line = Match { start: at(3, 60), end: at(3, 70) };
        assert_eq!(hit_columns(&one_line, 3, 40), (39, 39));
        assert_eq!(hit_columns(&one_line, 3, 80), (60, 70));
    }

    #[test]
    fn a_sliver_of_a_window_still_gets_a_usable_grid() {
        assert_eq!(cells(20, 8.0, 10.0, MIN_COLUMNS), MIN_COLUMNS);
        assert_eq!(cells(0, 8.0, 10.0, MIN_ROWS), MIN_ROWS);
        assert_eq!(cells(100, 8.0, 65535.0, MIN_ROWS), MIN_ROWS);
        assert_eq!(cells(1010, 8.0, 5.0, MIN_COLUMNS), 125);
        assert_eq!((MIN_COLUMNS, MIN_ROWS), (8, 3));
    }

    #[test]
    fn durations() {
        let f = |ms| format_duration(Duration::from_millis(ms));
        assert_eq!([f(12), f(1500), f(125_000), f(3_720_000)], ["12ms", "1.5s", "2m 05s", "1h 02m"]);
    }

    #[test]
    fn color_cube() {
        let theme = &config::THEMES[0].1;
        assert_eq!(indexed(theme, 16), [0, 0, 0]);
        assert_eq!(indexed(theme, 231), [255, 255, 255]);
        assert_eq!(indexed(theme, 208), [255, 135, 0]);
        assert_eq!(indexed(theme, 255), [238, 238, 238]);
    }

    /// A state after these, in which `~` stands for a prompt of ours and `>` for one at the far end.
    fn state(parts: &[&str]) -> State {
        let part = |part: &&str| match part.split_once(' ') {
            None if *part == "~" => "\x1b]133;A;kubbur=local\x07% \x1b]133;B\x07".to_string(),
            None if *part == ">" => "\x1b]133;A;kubbur=Linux/bash\x07$ \x1b]133;B\x07".to_string(),
            Some(("run", command)) => format!("\r\n\x1b]133;C;cmdline_url={command}\x07"),
            Some(("done", who)) => format!("\x1b]133;D;0{who}\x07"),
            Some(("cd", dir)) => format!("\x1b]7;file://{dir}\x07"),
            _ => part.to_string(),
        };
        State::of(Size { columns: 40, rows: 10 }, 100, parts.iter().map(part).collect::<String>().as_bytes())
    }

    /// What happened, a title given in the launch config and one set by the program, and the two it makes.
    type Titled<'a> = (&'a [&'a str], Option<&'a str>, Option<&'a str>, &'a str, &'a str);

    #[test]
    fn titles() {
        let home = config::home().display().to_string();
        let (docs, in_home) = (format!("cd {home}/my/docs"), format!("cd {home}"));
        let cases: [Titled; 18] = [
            // Before there is anything to say.
            (&[], None, None, "Kubbur", "Kubbur"),
            (&[], None, Some("vim"), "vim", "vim"),
            (&[], Some("api"), None, "api", "api"),
            // At the prompt: where you are. What a program left behind as its title is old.
            (&["cd /", "~"], None, None, "📁 kubbur - /", "📁 /"),
            (&["cd /usr/lib", "~"], None, None, "📁 kubbur - /usr/lib", "📁 lib"),
            (&["cd /usr/lib", "~"], None, Some("old"), "📁 kubbur - /usr/lib", "📁 lib"),
            (&[&docs, "~"], None, None, "📁 kubbur - ~/my/docs", "📁 docs"),
            (&[&in_home, "~"], None, None, "📁 kubbur - ~", "📁 ~"),
            (&["cd /x", "~"], Some("api"), Some("old"), "api", "api"),
            // While something runs: that, or what it says of itself.
            (&["cd /x", "~", "run git push --secret"], None, None, "🌿 git push - /x", "🌿 git push"),
            (&["cd /x", "~", "run sudo make"], None, None, "🔨 make - /x", "🔨 make"),
            (&["~", "run make"], None, None, "🔨 make", "🔨 make"),
            (&["cd /x", "~", "run vim a.txt"], None, Some("a - VIM"), "a - VIM", "a - VIM"),
            (&["cd /x", "~", "run vim a.txt"], None, Some("  "), "📝 vim - /x", "📝 vim"),
            (&["cd /x", "~", "run vim a.txt"], Some("api"), Some("a - VIM"), "📝 api", "📝 api"),
            // On another machine: the session.
            (&["cd /x", "~", "run ssh pi", ">"], None, None, "🌐 ssh pi", "🌐 ssh pi"),
            (&["cd /x", "~", "run ssh pi", ">", "run make"], None, None, "🔨 make - ssh pi", "🔨 make"),
            (&["cd /x", "~", "run ssh pi", ">", "done ;kubbur=local", "~"], None, None, "📁 kubbur - /x", "📁 x"),
        ];
        for (parts, fixed, program, whole, short) in cases {
            assert_eq!(title(&state(parts), fixed, program), (whole.into(), short.into()), "{parts:?} {fixed:?} {program:?}");
        }
    }

    #[test]
    fn the_place_is_the_last_machine_and_the_folder_here() {
        let of = |parts: &[&str]| {
            let (host, dir) = place(&state(parts));
            (host.unwrap_or_default(), dir.unwrap_or_default().display().to_string())
        };
        let at = |host: &str, dir: &str| (host.to_string(), dir.to_string());
        assert_eq!(of(&[]), at("", ""));
        assert_eq!(of(&["cd /x", "~"]), at("", "/x"));
        assert_eq!(of(&["cd /x", "~", "run make"]), at("", "/x"));
        assert_eq!(of(&["cd /x", "~", "run ssh me@pi"]), at("pi", "/x"));
        assert_eq!(of(&["cd /x", "~", "run ssh pi", ">"]), at("pi", "/x"));
        assert_eq!(of(&["cd /x", "~", "run ssh pi", ">", "run make"]), at("pi", "/x"));
        assert_eq!(of(&["cd /x", "~", "run ssh pi", ">", "run ssh nas"]), at("nas", "/x"));
        assert_eq!(of(&["cd /x", "~", "run ssh pi", ">", "done ;kubbur=local", "~"]), at("", "/x"));
    }

    #[test]
    fn what_is_written_next_to_a_prompt() {
        let note = |exit, ms: Option<u64>, selected| annotation(&Block { id: 0, command: None, started: None, duration: ms.map(Duration::from_millis), exit }, selected);
        assert_eq!(note(Some(0), None, true), None);
        assert_eq!(note(Some(0), Some(999), false), None);
        assert_eq!(note(None, Some(999), true).as_deref(), Some("999ms"));
        assert_eq!(note(Some(0), Some(1000), false).as_deref(), Some("1.0s"));
        assert_eq!(note(Some(1), Some(5), false).as_deref(), Some("exit 1"));
        assert_eq!(note(Some(130), Some(61_000), false).as_deref(), Some("exit 130  1m 01s"));
    }

    #[test]
    fn durations_change_their_form_at_the_minute_and_the_hour() {
        let f = |ms| format_duration(Duration::from_millis(ms));
        assert_eq!([f(0), f(999), f(1000), f(59_999), f(60_000)], ["0ms", "999ms", "1.0s", "59.9s", "1m 00s"]);
        assert_eq!([f(3_599_999), f(3_600_000), f(360_000_000)], ["59m 59s", "1h 00m", "100h 00m"]);
    }

    #[test]
    fn names_of_programs() {
        let name = |command: Option<&str>| program_name(&Block { id: 0, command: command.map(String::from), started: None, duration: None, exit: None });
        for (command, program) in [("vim x", "vim"), ("/usr/bin/top -d 1", "top"), ("A=1 B=2 make", "make"), ("A=1", "command"), ("", "command")] {
            assert_eq!(name(Some(command)), program);
        }
        assert_eq!(name(None), "command");
    }

    #[test]
    fn text_that_does_not_fit() {
        assert_eq!(wrap("abcde", 2), ["ab", "cd", "e"]);
        assert_eq!(wrap("þæö", 0), ["þ", "æ", "ö"]);
        assert!(wrap("", 5).is_empty());
        assert_eq!([tail("þæö", 2), tail("þæö", 9), tail("þæö", 0)], ["æö", "þæö", ""]);
    }

    #[test]
    fn colours_between_two() {
        let (a, b) = ([0, 100, 255], [255, 0, 255]);
        assert_eq!([mix(a, b, 0.0), mix(a, b, 1.0), mix(a, b, 0.5)], [a, b, [128, 50, 255]]);
        let theme = &config::THEMES[0].1;
        assert_eq!([indexed(theme, 9), indexed(theme, 232), indexed(theme, 17), indexed(theme, 9999)], [theme.ansi[9], [8; 3], [0, 0, 95], theme.foreground]);
    }

    #[test]
    fn links_end_where_they_do_in_a_sentence() {
        for (text, url) in [
            ("https://a.is", "https://a.is"), ("https://a.is/", "https://a.is/"), ("\"https://a.is/b\"", "https://a.is/b"), ("<https://a.is>", "https://a.is"),
            ("https://a.is/x?a=1&b=2#c", "https://a.is/x?a=1&b=2#c"), ("https://a.is!?.", "https://a.is"), ("[x](https://a.is)", "https://a.is"), ("(see https://a.is/(b))", "https://a.is/(b)"),
            ("url=https://a.is,", "https://a.is"), ("https://þ.is/æ", "https://þ.is/æ"), ("https://a.is:8080/x:", "https://a.is:8080/x"), ("`https://a.is`", "https://a.is"),
        ] {
            let chars: Vec<char> = text.chars().collect();
            let found: Vec<Option<String>> = (0..chars.len()).map(|at| url_at(&chars, at)).collect();
            assert!(found.iter().flatten().all(|found| found == url), "{text}: {found:?}");
            // On each of its characters and nowhere else.
            let at: String = chars.iter().zip(&found).filter(|(_, found)| found.is_some()).map(|(c, _)| *c).collect();
            assert_eq!(at, url, "{text}");
        }
        for text in ["http", "https:/a.is", "a.is", "mailto:a@b.is", ""] {
            let chars: Vec<char> = text.chars().collect();
            assert!((0..=chars.len()).all(|at| url_at(&chars, at).is_none()), "{text}");
        }
    }

    #[test]
    fn a_match_is_brought_into_view() {
        let lines: String = (0..200).map(|n| format!("line {n}.\r\n")).collect();
        let mut state = State::of(Size { columns: 20, rows: 10 }, 1000, lines.as_bytes());
        for n in [0, 1, 5, 100, 188, 189, 190, 198, 199, 50, 0] {
            let mut search = Search::new(None);
            search.query = format!("line {n}.");
            search.scan(&state.term, 1, false);
            reveal(&mut state.term, &search, 2);
            let grid = state.term.grid();
            let row = search.current(grid.history_size()).unwrap().start.line.0 + grid.display_offset() as i32;
            // Below the command pinned to the top and above the search, unless there is nothing more to scroll.
            let end = grid.display_offset() == 0 || grid.display_offset() == grid.history_size();
            assert!((1..=7).contains(&row) || end && (0..10).contains(&row), "line {n} is on row {row}");
        }
    }
}
