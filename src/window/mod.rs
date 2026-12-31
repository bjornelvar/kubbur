//! Windows, and what happens to them. AppKit has them on the Mac, Xlib on Linux, which is only for
//! testing.
//!
//! - `run(app)`: hands the app its events until `quit`. Everything here is for the main thread,
//!   which that is, apart from `wake`.
//! - `Window::new(dark)`: a window that is not shown yet.
//! - `redraw`: asks for one `Redraw`, however often it is called before that comes.

#[cfg(target_os = "macos")]
mod appkit;
#[cfg(target_os = "macos")]
pub use appkit::{OptionAsAlt, Window, run, wake};
#[cfg(not(target_os = "macos"))]
mod x11;
#[cfg(not(target_os = "macos"))]
pub use x11::{Clipboard, Picture, Window, run, wake};

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;

/// Not every system sends them all, nor all of those below.
#[allow(dead_code)]
pub enum Event {
    /// Comes first. Windows can be opened from now on.
    Started,
    /// Somebody may have called `wake`.
    Wake,
    Window(WindowId, WindowEvent),
    /// The program is about to end, whatever is open.
    Quitting,
}

#[allow(dead_code)]
pub enum WindowEvent {
    Redraw,
    Key(KeyPress),
    /// The keys held down now, and whether the left and the right Option are.
    Modifiers(Mods, (bool, bool)),
    /// Text from an input method, or a dead key and the one after it.
    Commit(String),
    /// Text an input method is still working on. Empty when it is done.
    Preedit(String),
    MouseMoved(f64, f64),
    MouseButton(MouseButton, bool),
    Wheel(Wheel),
    Resized(Pixels),
    /// It went to a display with pixels of another size.
    ScaleChanged,
    /// Nothing of it can be seen, or something can again.
    Occluded(bool),
    Focused(bool),
    Dropped(PathBuf),
    CloseRequested,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WindowId(usize);

impl WindowId {
    fn next() -> Self {
        thread_local!(static LAST: Cell<usize> = const { Cell::new(0) });
        Self(LAST.replace(LAST.get() + 1) + 1)
    }
}

/// The size of a window without its title bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// How far down the text is to go.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub enum Wheel {
    Lines(f64),
    Pixels(f64),
}

#[derive(Debug, PartialEq)]
pub struct KeyPress {
    pub key: Key,
    /// What it types.
    pub text: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Key {
    Named(NamedKey),
    /// With Shift taken into account, and Option where it writes something.
    Character(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NamedKey {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    Enter,
    Tab,
    Space,
    Backspace,
    Escape,
    /// F1 to F20.
    F(u8),
}

impl NamedKey {
    fn text(self) -> Option<&'static str> {
        match self {
            NamedKey::Enter => Some("\r"),
            NamedKey::Tab => Some("\t"),
            NamedKey::Space => Some(" "),
            NamedKey::Backspace => Some("\x08"),
            NamedKey::Escape => Some("\x1b"),
            _ => None,
        }
    }
}

impl KeyPress {
    fn named(key: NamedKey) -> Self {
        Self { key: Key::Named(key), text: key.text().map(String::from) }
    }
}

crate::flags::flags! {
    /// Modifier keys that are held down. Super is Cmd.
    Mods: u8 {
        SHIFT = 1 << 0,
        CONTROL = 1 << 1,
        ALT = 1 << 2,
        SUPER = 1 << 3,
    }
}

impl Mods {
    pub fn shift(self) -> bool {
        self.contains(Mods::SHIFT)
    }

    pub fn control(self) -> bool {
        self.contains(Mods::CONTROL)
    }

    pub fn alt(self) -> bool {
        self.contains(Mods::ALT)
    }

    pub fn command(self) -> bool {
        self.contains(Mods::SUPER)
    }
}

type App = RefCell<dyn FnMut(Event)>;

/// What `run` was given, and what is waiting for it.
#[derive(Default)]
struct Loop {
    /// Never dropped: the Mac ends the program from inside of it.
    app: Cell<Option<&'static App>>,
    events: RefCell<VecDeque<Event>>,
    redraws: RefCell<Vec<WindowId>>,
    done: Cell<bool>,
}

thread_local!(static LOOP: Loop = Loop::default());

/// Makes `run` return.
pub fn quit() {
    LOOP.with(|l| l.done.set(true));
    wake();
}

fn done() -> bool {
    LOOP.with(|l| l.done.get())
}

fn start(app: impl FnMut(Event) + 'static) {
    LOOP.with(|l| l.app.set(Some(Box::leak(Box::new(RefCell::new(app))))));
}

/// Hands an event to the app. Much of what the app does to a window comes back at once as another
/// event. That one waits until the app is done with this.
fn send(event: Event) {
    LOOP.with(|l| {
        l.events.borrow_mut().push_back(event);
        let Some(app) = l.app.get() else { return };
        let Ok(mut app) = app.try_borrow_mut() else { return };
        loop {
            let next = l.events.borrow_mut().pop_front();
            let Some(event) = next else { return };
            app(event);
        }
    });
}

/// The app is in the middle of an event.
#[cfg(target_os = "macos")]
fn busy() -> bool {
    LOOP.with(|l| l.app.get().is_none_or(|app| app.try_borrow_mut().is_err()))
}

fn redraw(id: WindowId) {
    LOOP.with(|l| {
        let mut redraws = l.redraws.borrow_mut();
        if !redraws.contains(&id) {
            redraws.push(id);
        }
    });
    wake();
}

/// Called whenever there is nothing else to do: many changes in a row are drawn once.
fn draw() {
    for id in LOOP.with(|l| l.redraws.take()) {
        send(Event::Window(id, WindowEvent::Redraw));
    }
}
