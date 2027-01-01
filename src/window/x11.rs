//! Windows on Linux, with Xlib. Only for testing: no dropping of files, no tabs, no scaling.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{Event, Key, KeyPress, LOOP, Mods, MouseButton, NamedKey, Pixels, Wheel, WindowEvent, WindowId, done, draw, redraw, send, start};

type Xid = c_ulong;

/// An XEvent. The fields are where all the ones used here have them on a 64-bit system.
#[repr(C)]
#[derive(Clone, Copy)]
struct Raw {
    long: [c_long; 24],
}

impl Raw {
    fn int(&self, at: usize) -> c_int {
        (self.long[at / 8] >> (at % 8 * 8)) as c_int
    }
}

/// The start of an XImage, as XCreateImage makes it. The rest is only for Xlib.
type Image = *mut c_void;

#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const c_char) -> *mut c_void;
    fn XDefaultRootWindow(display: *mut c_void) -> Xid;
    fn XDefaultVisual(display: *mut c_void, screen: c_int) -> *mut c_void;
    fn XDefaultGC(display: *mut c_void, screen: c_int) -> *mut c_void;
    fn XConnectionNumber(display: *mut c_void) -> c_int;
    fn XCreateSimpleWindow(
        display: *mut c_void, parent: Xid, x: c_int, y: c_int, width: c_uint, height: c_uint, border: c_uint, border_color: c_ulong, color: c_ulong,
    ) -> Xid;
    fn XDestroyWindow(display: *mut c_void, window: Xid) -> c_int;
    fn XSelectInput(display: *mut c_void, window: Xid, mask: c_long) -> c_int;
    fn XMapRaised(display: *mut c_void, window: Xid) -> c_int;
    fn XMoveWindow(display: *mut c_void, window: Xid, x: c_int, y: c_int) -> c_int;
    fn XResizeWindow(display: *mut c_void, window: Xid, width: c_uint, height: c_uint) -> c_int;
    fn XTranslateCoordinates(
        display: *mut c_void, from: Xid, to: Xid, x: c_int, y: c_int, new_x: *mut c_int, new_y: *mut c_int, child: *mut Xid,
    ) -> c_int;
    fn Xutf8SetWMProperties(
        display: *mut c_void, window: Xid, title: *const c_char, icon: *const c_char, argv: *const c_void, argc: c_int,
        normal: *const c_void, hints: *const c_void, class: *const c_void,
    );
    fn XSetWMProtocols(display: *mut c_void, window: Xid, protocols: *const Xid, count: c_int) -> c_int;
    fn XInternAtom(display: *mut c_void, name: *const c_char, only_if_exists: c_int) -> Xid;
    fn XPending(display: *mut c_void) -> c_int;
    fn XNextEvent(display: *mut c_void, event: *mut Raw) -> c_int;
    fn XFilterEvent(event: *mut Raw, window: Xid) -> c_int;
    fn XCheckTypedWindowEvent(display: *mut c_void, window: Xid, kind: c_int, event: *mut Raw) -> c_int;
    fn XSendEvent(display: *mut c_void, window: Xid, propagate: c_int, mask: c_long, event: *const Raw) -> c_int;
    fn XRefreshKeyboardMapping(event: *mut Raw) -> c_int;
    fn XOpenIM(display: *mut c_void, database: *const c_void, name: *const c_char, class: *const c_char) -> *mut c_void;
    fn XCreateIC(im: *mut c_void, ...) -> *mut c_void;
    fn XDestroyIC(ic: *mut c_void);
    fn XSetICFocus(ic: *mut c_void);
    fn Xutf8LookupString(ic: *mut c_void, event: *mut Raw, buffer: *mut u8, size: c_int, symbol: *mut c_ulong, status: *mut c_int) -> c_int;
    fn XLookupKeysym(event: *mut Raw, index: c_int) -> c_ulong;
    fn XCreateFontCursor(display: *mut c_void, shape: c_uint) -> Xid;
    fn XDefineCursor(display: *mut c_void, window: Xid, cursor: Xid) -> c_int;
    fn XCreateImage(
        display: *mut c_void, visual: *mut c_void, depth: c_uint, format: c_int, offset: c_int, data: *const c_void, width: c_uint,
        height: c_uint, pad: c_int, row: c_int,
    ) -> Image;
    fn XPutImage(
        display: *mut c_void, window: Xid, gc: *mut c_void, image: Image, x: c_int, y: c_int, to_x: c_int, to_y: c_int, width: c_uint, height: c_uint,
    ) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
    fn XSetSelectionOwner(display: *mut c_void, selection: Xid, owner: Xid, time: c_ulong) -> c_int;
    fn XConvertSelection(display: *mut c_void, selection: Xid, target: Xid, property: Xid, window: Xid, time: c_ulong) -> c_int;
    fn XChangeProperty(
        display: *mut c_void, window: Xid, property: Xid, kind: Xid, bits: c_int, mode: c_int, data: *const c_void, count: c_int,
    ) -> c_int;
    fn XGetWindowProperty(
        display: *mut c_void, window: Xid, property: Xid, offset: c_long, length: c_long, delete: c_int, wanted: Xid, kind: *mut Xid,
        bits: *mut c_int, count: *mut c_ulong, left: *mut c_ulong, data: *mut *mut c_void,
    ) -> c_int;
}

unsafe extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
}

/// The connection, and what every window shares.
#[derive(Clone, Copy)]
struct Display {
    raw: *mut c_void,
    im: *mut c_void,
    /// A window that is never shown, which has the clipboard.
    hidden: Xid,
    close: Xid,
    protocols: Xid,
}

/// What the events of a window are told apart by, and what it was last known to be.
struct State {
    id: WindowId,
    xid: Xid,
    ic: *mut c_void,
    size: Cell<Pixels>,
    mods: Cell<Mods>,
    hand: Cell<bool>,
}

thread_local! {
    static DISPLAY: Cell<Option<Display>> = const { Cell::new(None) };
    static WINDOWS: RefCell<Vec<Rc<State>>> = const { RefCell::new(Vec::new()) };
    static LATER: RefCell<Vec<(Instant, WindowId)>> = const { RefCell::new(Vec::new()) };
    /// What we put on the clipboard.
    static COPIED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Written to when the loop is to go round.
static WAKE: OnceLock<File> = OnceLock::new();

/// About as often as a display shows a new picture.
const FRAME: Duration = Duration::from_millis(16);

fn atom(display: *mut c_void, name: &CStr) -> Xid {
    // SAFETY: a string that ends.
    unsafe { XInternAtom(display, name.as_ptr(), 0) }
}

fn display() -> Display {
    DISPLAY.get().expect("`run` opens it")
}

pub fn wake() {
    if let Some(mut pipe) = WAKE.get() {
        // A full pipe wakes it too.
        let _ = pipe.write(&[0]);
    }
}

pub fn run(app: impl FnMut(Event) + 'static) -> Result<(), String> {
    // SAFETY: strings that end, and no other thread uses Xlib.
    let raw = unsafe {
        setlocale(6, c"".as_ptr());
        XOpenDisplay(null())
    };
    if raw.is_null() {
        return Err("could not reach an X server".into());
    }
    // SAFETY: the display is open. Without an input method keys still work, though not dead ones.
    let (im, hidden, socket) = unsafe {
        let hidden = XCreateSimpleWindow(raw, XDefaultRootWindow(raw), 0, 0, 1, 1, 0, 0, 0);
        (XOpenIM(raw, null(), null(), null()), hidden, XConnectionNumber(raw))
    };
    DISPLAY.set(Some(Display { raw, im, hidden, close: atom(raw, c"WM_DELETE_WINDOW"), protocols: atom(raw, c"WM_PROTOCOLS") }));
    let (mut woken, pipe) = std::io::pipe().map(|(from, to)| (File::from(std::os::fd::OwnedFd::from(from)), to)).map_err(|e| e.to_string())?;
    let _ = WAKE.set(File::from(std::os::fd::OwnedFd::from(pipe)));

    start(app);
    send(Event::Started);
    let mut last = Instant::now() - FRAME;
    while !done() {
        // SAFETY: the display is open, and the event is written before it is read.
        while unsafe { XPending(raw) } > 0 {
            let mut event = Raw { long: [0; 24] };
            // SAFETY: as above.
            unsafe { XNextEvent(raw, &mut event) };
            handle(&mut event);
        }
        send(Event::Wake);
        let now = Instant::now();
        LATER.with_borrow_mut(|later| {
            later.extract_if(.., |(at, _)| *at <= now).for_each(|(_, id)| redraw(id));
        });
        let waiting = LOOP.with(|l| !l.redraws.borrow().is_empty());
        if waiting && now >= last + FRAME {
            last = now;
            draw();
            continue;
        }
        // SAFETY: the display is open. What was asked for goes out, and may be answered already.
        if done() || unsafe { XPending(raw) } > 0 {
            continue;
        }
        let next = LATER.with_borrow(|later| later.iter().map(|(at, _)| *at).min());
        let next = if waiting { Some(next.map_or(last + FRAME, |next| next.min(last + FRAME))) } else { next };
        let timeout = next.map(|next| next.saturating_duration_since(now));
        if let Ok([_, true]) = crate::sys::wait([socket, woken.as_raw_fd()], timeout) {
            let _ = woken.read(&mut [0; 4096]);
        }
    }
    Ok(())
}

const KEY_PRESS: c_int = 2;
const KEY_RELEASE: c_int = 3;
const BUTTON_PRESS: c_int = 4;
const BUTTON_RELEASE: c_int = 5;
const MOTION: c_int = 6;
const FOCUS_IN: c_int = 9;
const FOCUS_OUT: c_int = 10;
const EXPOSE: c_int = 12;
const VISIBILITY: c_int = 15;
const CONFIGURE: c_int = 22;
const SELECTION_REQUEST: c_int = 30;
const SELECTION_NOTIFY: c_int = 31;
const CLIENT_MESSAGE: c_int = 33;
const MAPPING: c_int = 34;

fn handle(event: &mut Raw) {
    // SAFETY: an event that Xlib wrote. The input method may want it for itself.
    if unsafe { XFilterEvent(event, 0) } != 0 {
        return;
    }
    let kind = event.int(0);
    if kind == SELECTION_REQUEST {
        answer(event);
    } else if kind == MAPPING {
        // SAFETY: as above.
        unsafe { XRefreshKeyboardMapping(event) };
    }
    let xid = event.long[4] as Xid;
    let Some(state) = WINDOWS.with_borrow(|windows| windows.iter().find(|w| w.xid == xid).cloned()) else { return };
    let send = |event: WindowEvent| send(Event::Window(state.id, event));
    // Those of keys, buttons and motion all have these in the same place.
    let (x, y, held, detail) = (event.int(64) as f64, event.int(68) as f64, event.int(80), event.int(84));
    let hold = |mods: Mods| {
        if state.mods.replace(mods) != mods {
            send(WindowEvent::Modifiers(mods, (false, false)));
        }
    };
    match kind {
        KEY_PRESS | KEY_RELEASE => {
            let (symbol, text) = lookup(&state, event);
            // The event says what was held before it.
            let mut mods = mods(held);
            if let Some(this) = modifier(symbol) {
                mods.set(this, kind == KEY_PRESS);
                return hold(mods);
            }
            hold(mods);
            if kind == KEY_PRESS {
                if let Some(press) = key_press(symbol, &text) {
                    send(WindowEvent::Key(press));
                } else if !text.is_empty() {
                    send(WindowEvent::Commit(text));
                }
            }
        },
        BUTTON_PRESS | BUTTON_RELEASE => {
            hold(mods(held));
            send(WindowEvent::MouseMoved(x, y));
            let pressed = kind == BUTTON_PRESS;
            match detail {
                1 => send(WindowEvent::MouseButton(MouseButton::Left, pressed)),
                2 => send(WindowEvent::MouseButton(MouseButton::Middle, pressed)),
                3 => send(WindowEvent::MouseButton(MouseButton::Right, pressed)),
                4 | 5 if pressed => send(WindowEvent::Wheel(Wheel::Lines(if detail == 4 { 1.0 } else { -1.0 }))),
                _ => {},
            }
        },
        MOTION => {
            hold(mods(held));
            send(WindowEvent::MouseMoved(x, y));
        },
        FOCUS_IN => {
            // SAFETY: the context lives as long as the window.
            unsafe {
                if !state.ic.is_null() {
                    XSetICFocus(state.ic);
                }
            }
            send(WindowEvent::Focused(true));
        },
        FOCUS_OUT => {
            hold(Mods::empty());
            send(WindowEvent::Focused(false));
        },
        EXPOSE => redraw(state.id),
        VISIBILITY => send(WindowEvent::Occluded(event.int(40) == 2)),
        CONFIGURE => {
            let size = Pixels { width: event.int(56) as u32, height: event.int(60) as u32 };
            if state.size.replace(size) != size {
                send(WindowEvent::Resized(size));
            }
        },
        CLIENT_MESSAGE => {
            let display = display();
            if event.long[5] as Xid == display.protocols && event.long[7] as Xid == display.close {
                send(WindowEvent::CloseRequested);
            }
        },
        _ => {},
    }
}

fn mods(held: c_int) -> Mods {
    let mut mods = Mods::empty();
    for (bit, flag) in [(1, Mods::SHIFT), (4, Mods::CONTROL), (8, Mods::ALT), (64, Mods::SUPER)] {
        mods.set(flag, held & bit != 0);
    }
    mods
}

/// The keysym of a key, and what it types.
fn lookup(state: &State, event: &mut Raw) -> (c_ulong, String) {
    let (mut symbol, mut buffer, mut status) = (0, [0u8; 256], 0);
    if event.int(0) == KEY_RELEASE {
        // The input method only knows of those that are pressed.
        // SAFETY: a key event.
        return (unsafe { XLookupKeysym(event, 0) }, String::new());
    }
    if state.ic.is_null() {
        return (0, String::new());
    }
    // SAFETY: a key event, and there is as much room as it says.
    let len = unsafe { Xutf8LookupString(state.ic, event, buffer.as_mut_ptr(), buffer.len() as c_int, &mut symbol, &mut status) };
    let text = buffer.get(..len.max(0) as usize).unwrap_or_default();
    // Only XLookupKeySym and XLookupBoth mean that the symbol is one.
    (if matches!(status, 3 | 4) { symbol } else { 0 }, String::from_utf8_lossy(text).into_owned())
}

fn modifier(symbol: c_ulong) -> Option<Mods> {
    Some(match symbol {
        0xffe1 | 0xffe2 => Mods::SHIFT,
        0xffe3 | 0xffe4 => Mods::CONTROL,
        0xffe7..=0xffea => Mods::ALT,
        0xffeb | 0xffec => Mods::SUPER,
        _ => return None,
    })
}

fn key_press(symbol: c_ulong, text: &str) -> Option<KeyPress> {
    let named = match symbol {
        0x20 => NamedKey::Space,
        0xff08 => NamedKey::Backspace,
        0xff09 | 0xfe20 => NamedKey::Tab,
        0xff0d | 0xff8d => NamedKey::Enter,
        0xff1b => NamedKey::Escape,
        0xff50 | 0xff95 => NamedKey::Home,
        0xff51 | 0xff96 => NamedKey::ArrowLeft,
        0xff52 | 0xff97 => NamedKey::ArrowUp,
        0xff53 | 0xff98 => NamedKey::ArrowRight,
        0xff54 | 0xff99 => NamedKey::ArrowDown,
        0xff55 | 0xff9a => NamedKey::PageUp,
        0xff56 | 0xff9b => NamedKey::PageDown,
        0xff57 | 0xff9c => NamedKey::End,
        0xff63 | 0xff9e => NamedKey::Insert,
        0xffff | 0xff9f => NamedKey::Delete,
        0xffbe..=0xffd1 => NamedKey::F((symbol - 0xffbe) as u8 + 1),
        _ => {
            // Most of the others are their character, or have it in them.
            let code = match symbol {
                0x21..=0x7e | 0xa1..=0xff => symbol as u32,
                0x0100_0100..=0x0110_ffff => symbol as u32 & 0xff_ffff,
                _ => return None,
            };
            return Some(KeyPress { key: Key::Character(char::from_u32(code)?.into()), text: Some(text.into()) });
        },
    };
    Some(KeyPress::named(named))
}

pub struct Window(Rc<State>);

impl Window {
    pub fn new(_dark: bool) -> Result<Self, String> {
        let display = display();
        let size = Pixels { width: 800, height: 600 };
        // Keys, buttons, motion, what is uncovered, structure and focus.
        let mask = 0b1111 | 1 << 6 | 1 << 15 | 1 << 16 | 1 << 17 | 1 << 21;
        // SAFETY: the display is open, and the list of names ends in null.
        let (xid, ic) = unsafe {
            let root = XDefaultRootWindow(display.raw);
            let xid = XCreateSimpleWindow(display.raw, root, 0, 0, size.width, size.height, 0, 0, 0);
            XSelectInput(display.raw, xid, mask);
            XSetWMProtocols(display.raw, xid, &display.close, 1);
            let ic = if display.im.is_null() {
                null_mut()
            } else {
                // XIMPreeditNothing | XIMStatusNothing
                let style: c_long = 0x0008 | 0x0400;
                XCreateIC(display.im, c"inputStyle".as_ptr(), style, c"clientWindow".as_ptr(), xid, c"focusWindow".as_ptr(), xid, null::<c_void>())
            };
            (xid, ic)
        };
        let state = State { id: WindowId::next(), xid, ic, size: Cell::new(size), mods: Cell::default(), hand: Cell::new(false) };
        let window = Self(Rc::new(state));
        window.set_title("Kubbur");
        WINDOWS.with_borrow_mut(|windows| windows.push(window.0.clone()));
        Ok(window)
    }

    pub fn id(&self) -> WindowId {
        self.0.id
    }

    pub fn picture(&self) -> Picture {
        Picture(self.0.xid)
    }

    pub fn set_title(&self, title: &str) {
        let title = CString::new(title.replace('\0', "")).unwrap_or_default();
        // SAFETY: a string that ends; the rest is left as it is.
        unsafe { Xutf8SetWMProperties(display().raw, self.0.xid, title.as_ptr(), title.as_ptr(), null(), 0, null(), null(), null()) }
    }

    pub fn scale(&self) -> f64 {
        1.0
    }

    pub fn size(&self) -> Pixels {
        self.0.size.get()
    }

    pub fn resize(&self, size: Pixels) {
        // SAFETY: a window of ours.
        unsafe { XResizeWindow(display().raw, self.0.xid, size.width.max(1), size.height.max(1)) };
        self.0.size.set(size);
    }

    pub fn redraw(&self) {
        redraw(self.id());
    }

    /// The window may be gone by then.
    pub fn redraw_after(&self, wait: Duration) {
        LATER.with_borrow_mut(|later| later.push((Instant::now() + wait, self.id())));
    }

    pub fn show(&self) {
        // SAFETY: a window of ours. The window manager gives it the keyboard.
        unsafe { XMapRaised(display().raw, self.0.xid) };
    }

    pub fn focus(&self) {}

    /// Puts it a little down and to the right of another, so that both can be seen.
    pub fn step_aside(&self, from: &Window) {
        let (mut x, mut y, mut child) = (0, 0, 0);
        // SAFETY: windows of ours.
        unsafe {
            XTranslateCoordinates(display().raw, from.0.xid, XDefaultRootWindow(display().raw), 0, 0, &mut x, &mut y, &mut child);
            XMoveWindow(display().raw, self.0.xid, x + 28, y + 28);
        }
    }

    /// Whether the mouse pointer is a hand, as over a link.
    pub fn set_hand(&self, on: bool) {
        if self.0.hand.replace(on) != on {
            let (hand, arrow) = (60, 68);
            // SAFETY: a window of ours. The server keeps both, however often they are asked for.
            unsafe { XDefineCursor(display().raw, self.0.xid, XCreateFontCursor(display().raw, if on { hand } else { arrow })) };
        }
    }

    pub fn set_input_area(&self, _x: f64, _y: f64, _width: f64, _height: f64) {}

    pub fn call_attention(&self) {}
}

impl Drop for Window {
    fn drop(&mut self) {
        WINDOWS.with_borrow_mut(|windows| windows.retain(|w| w.id != self.0.id));
        // SAFETY: ours, and its events are not looked at any more.
        unsafe {
            if !self.0.ic.is_null() {
                XDestroyIC(self.0.ic);
            }
            XDestroyWindow(display().raw, self.0.xid);
        }
    }
}

/// Where the pixels of a window go.
pub struct Picture(Xid);

impl Picture {
    #[cfg(test)]
    pub fn none() -> Self {
        Self(0)
    }

    pub fn show(&self, pixels: &[[u8; 4]], width: u32, height: u32) {
        assert_eq!(pixels.len(), width as usize * height as usize);
        let display = display().raw;
        // SAFETY: as many pixels as it says. Freed without them, which are not Xlib's: `XFree` is all
        // that XDestroyImage does apart from that.
        unsafe {
            let image = XCreateImage(display, XDefaultVisual(display, 0), 24, 2, 0, pixels.as_ptr().cast(), width, height, 32, 0);
            if !image.is_null() {
                XPutImage(display, self.0, XDefaultGC(display, 0), image, 0, 0, 0, 0, width, height);
                XFree(image);
            }
        }
    }
}

// --- clipboard ---------------------------------------------------------

pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }

    pub fn set_text(&mut self, text: String) -> Result<(), String> {
        COPIED.set(text);
        let display = display();
        // SAFETY: a window of ours, which then has the clipboard until somebody else copies.
        unsafe { XSetSelectionOwner(display.raw, atom(display.raw, c"CLIPBOARD"), display.hidden, 0) };
        Ok(())
    }

    pub fn get_text(&mut self) -> Result<String, String> {
        let Display { raw, hidden, .. } = display();
        let (text, here) = (atom(raw, c"UTF8_STRING"), atom(raw, c"KUBBUR"));
        let mut event = Raw { long: [0; 24] };
        // SAFETY: a window of ours, and events that Xlib writes.
        unsafe { XConvertSelection(raw, atom(raw, c"CLIPBOARD"), text, here, hidden, 0) };
        for _ in 0..200 {
            // The clipboard may be our own, or the other program slow.
            // SAFETY: as above.
            unsafe {
                if XCheckTypedWindowEvent(raw, hidden, SELECTION_REQUEST, &mut event) != 0 {
                    answer(&event);
                }
                if XCheckTypedWindowEvent(raw, hidden, SELECTION_NOTIFY, &mut event) != 0 {
                    return if event.long[7] == 0 { Err("no text on the clipboard".into()) } else { property(raw, hidden, here, text) };
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("the clipboard did not answer".into())
    }
}

/// Takes the text out of a property. Not one that comes in parts, which only very long texts do.
fn property(display: *mut c_void, window: Xid, name: Xid, wanted: Xid) -> Result<String, String> {
    let (mut kind, mut bits, mut count, mut left, mut data) = (0, 0, 0, 0, null_mut());
    // SAFETY: the data is `count` bytes, and ours to free.
    unsafe {
        XGetWindowProperty(display, window, name, 0, c_long::from(i32::MAX / 4), 1, 0, &mut kind, &mut bits, &mut count, &mut left, &mut data);
        if data.is_null() {
            return Err("no text on the clipboard".into());
        }
        let text = (kind == wanted && bits == 8)
            .then(|| String::from_utf8_lossy(std::slice::from_raw_parts(data.cast(), count as usize)).into_owned());
        XFree(data);
        text.ok_or("no text on the clipboard".into())
    }
}

/// Another program pastes what was copied here.
fn answer(request: &Raw) {
    let display = display().raw;
    let [requestor, selection, target, property, time] = [5, 6, 7, 8, 9].map(|at| request.long[at]);
    let property = if property == 0 { target } else { property };
    let (text, targets) = (atom(display, c"UTF8_STRING"), atom(display, c"TARGETS"));
    let (window, to) = (requestor as Xid, property as Xid);
    // SAFETY: the data is as long as it says, and is copied.
    let done = COPIED.with_borrow(|copied| unsafe {
        if target as Xid == targets {
            let (atoms, all) = (4, [targets, text]);
            XChangeProperty(display, window, to, atoms, 32, 0, all.as_ptr().cast(), all.len() as c_int);
        } else if target as Xid == text {
            XChangeProperty(display, window, to, text, 8, 0, copied.as_ptr().cast(), copied.len() as c_int);
        } else {
            return false;
        }
        true
    });
    let mut reply = Raw { long: [0; 24] };
    reply.long[0] = c_long::from(SELECTION_NOTIFY);
    (reply.long[4], reply.long[5], reply.long[6], reply.long[7], reply.long[8]) =
        (requestor, selection, target, if done { property } else { 0 }, time);
    // SAFETY: an event like the one Xlib would write.
    unsafe { XSendEvent(display, window, 0, 0, &reply) };
}
