//! What only a Mac has. Tabs are native: AppKit does the work, and they can be reordered, dragged
//! out into their own window and dropped back into another one.

use std::ffi::c_void;
use std::ptr::null_mut;

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::objc::{Id, Obj, class, list, msg, pool, selector, string, text};

pub fn view(window: &Window) -> Id {
    match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr(),
        _ => null_mut(),
    }
}

fn ns_window(window: &Window) -> Option<Obj> {
    // SAFETY: a view, or nil.
    unsafe { msg![view(window), c"window"] }
}

/// Gives the title bar the theme's background, without a line below it.
pub fn blend_title_bar(window: &Window, background: [u8; 3]) {
    let Some(window) = ns_window(window) else { return };
    let [r, g, b] = background.map(|v| v as f64 / 255.0);
    // NSTitlebarSeparatorStyleNone
    let none = 1isize;
    // SAFETY: as documented.
    unsafe {
        let color: Option<Obj> = msg![class(c"NSColor"), c"colorWithSRGBRed:green:blue:alpha:", r, g, b, 1.0f64];
        let _: () = msg![&window, c"setBackgroundColor:", color.as_ref()];
        msg![&window, c"setTitlebarSeparatorStyle:", none]
    }
}

/// The name on the tab, where there is less room than in the title bar.
pub fn set_tab_title(window: &Window, title: &str) {
    let Some(window) = ns_window(window) else { return };
    // SAFETY: a window's tab is an NSWindowTab.
    unsafe {
        let tab: Option<Obj> = msg![&window, c"tab"];
        msg![tab.as_ref(), c"setTitle:", string(title)]
    }
}

/// The winit setting for the `option_as_alt` config value.
pub fn option_as_alt(setting: &str) -> winit::platform::macos::OptionAsAlt {
    use winit::platform::macos::OptionAsAlt;
    match setting {
        "left" => OptionAsAlt::OnlyLeft,
        "right" => OptionAsAlt::OnlyRight,
        "both" => OptionAsAlt::Both,
        _ => OptionAsAlt::None,
    }
}

/// Add a Window menu to the main menu and make it NSApp's windows menu, so AppKit puts the
/// window list and its tab items (next tab, move tab to new window, merge all windows) there itself.
/// The items have no target, so the key window gets them through the responder chain.
pub fn window_menu() {
    const CONTROL: usize = 1 << 18;
    const COMMAND: usize = 1 << 20;
    // SAFETY: as documented; each selector is an NSWindow action taking a sender.
    unsafe {
        let app: Option<Obj> = msg![class(c"NSApplication"), c"sharedApplication"];
        let Some(main): Option<Obj> = msg![app.as_ref(), c"mainMenu"] else { return };
        let new: Id = msg![class(c"NSMenu"), c"alloc"];
        let menu = Obj::own(msg![new, c"initWithTitle:", string("Window")]);
        let items = [
            ("Minimize", c"performMiniaturize:", "m", COMMAND),
            ("Zoom", c"performZoom:", "", 0),
            ("Enter Full Screen", c"toggleFullScreen:", "f", COMMAND | CONTROL),
        ];
        for (title, action, key, mask) in items {
            let new: Id = msg![class(c"NSMenuItem"), c"alloc"];
            let item = Obj::own(msg![new, c"initWithTitle:action:keyEquivalent:", string(title), selector(action), string(key)]);
            let _: () = msg![item.as_ref(), c"setKeyEquivalentModifierMask:", mask];
            let _: () = msg![menu.as_ref(), c"addItem:", item.as_ref()];
        }
        let item = Obj::own(msg![class(c"NSMenuItem"), c"new"]);
        let _: () = msg![item.as_ref(), c"setSubmenu:", menu.as_ref()];
        let _: () = msg![&main, c"addItem:", item.as_ref()];
        msg![app.as_ref(), c"setWindowsMenu:", menu.as_ref()]
    }
}

/// Put `child` in the same tab bar as `parent`, right after it.
pub fn add_tab(parent: &Window, child: &Window) {
    // NSWindowAbove
    let above = 1isize;
    if let (Some(parent), Some(child)) = (ns_window(parent), ns_window(child)) {
        // SAFETY: two windows.
        unsafe { msg![&parent, c"addTabbedWindow:ordered:", &child, above] }
    }
}

/// Which of `windows` share a tab bar: indices into `windows`, groups in order of their first
/// window, each group in tab order. A window without a tab bar is a group of one.
pub fn groups(windows: &[&Window]) -> Vec<Vec<usize>> {
    let ns: Vec<Option<Obj>> = windows.iter().map(|w| ns_window(w)).collect();
    let index_of = |other: &Obj| ns.iter().position(|w| w.as_ref().is_some_and(|w| w.id() == other.id()));
    let mut done = vec![false; windows.len()];
    let mut groups = Vec::new();
    for first in 0..windows.len() {
        if done[first] {
            continue;
        }
        // SAFETY: a list of windows, or nil.
        let tabbed = unsafe {
            let tabbed: Option<Obj> = msg![ns[first].as_ref(), c"tabbedWindows"];
            tabbed.map(|tabbed| list(&tabbed)).unwrap_or_default()
        };
        let mut group: Vec<usize> = tabbed.iter().filter_map(index_of).filter(|i| !done[*i]).collect();
        if !group.contains(&first) {
            group.push(first);
        }
        for &i in &group {
            done[i] = true;
        }
        groups.push(group);
    }
    groups
}

/// The system clipboard, with the same calls as arboard's so main.rs does not care which it has.
pub struct Clipboard;

// What the constants of AppKit's say, NSPasteboardTypeString among them.
const TEXT: &str = "public.utf8-plain-text";

impl Clipboard {
    pub fn new() -> Result<Self, String> {
        Ok(Clipboard)
    }

    pub fn set_text(&mut self, text: String) -> Result<(), String> {
        // SAFETY: as documented.
        let done: bool = unsafe {
            let pasteboard: Option<Obj> = msg![class(c"NSPasteboard"), c"generalPasteboard"];
            // It has to be cleared before new contents are written.
            let _: isize = msg![pasteboard.as_ref(), c"clearContents"];
            msg![pasteboard.as_ref(), c"setString:forType:", string(&text), string(TEXT)]
        };
        if done { Ok(()) } else { Err("the pasteboard refused the text".into()) }
    }

    pub fn get_text(&mut self) -> Result<String, String> {
        // SAFETY: as documented; what comes back is a string.
        unsafe {
            let pasteboard: Option<Obj> = msg![class(c"NSPasteboard"), c"generalPasteboard"];
            let found: Option<Obj> = msg![pasteboard.as_ref(), c"stringForType:", string(TEXT)];
            found.map(|found| text(&found)).ok_or_else(|| "no text on the pasteboard".into())
        }
    }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}

/// While on, no other program can read what is typed. It holds for the whole system and gets in the
/// way of other apps' shortcuts, so only for as long as needed. macOS counts the calls: one of each.
pub fn secure_input(on: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.swap(on, Ordering::Relaxed) != on {
        // SAFETY: neither takes anything, and they are called in pairs.
        unsafe { if on { EnableSecureEventInput() } else { DisableSecureEventInput() } };
    }
}

// Nothing else references the framework, and the classes below are looked up by name.
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

struct Note {
    title: String,
    body: String,
}

/// What a function that is called later with `note` looks like to Objective-C: a block, which is
/// copied as it is, pointer and all. The one it goes to calls it once.
#[repr(C)]
struct Block {
    class: *const c_void,
    flags: i32,
    reserved: i32,
    call: unsafe extern "C" fn(*const Block, i8, Id),
    descriptor: *const [usize; 2],
    note: *mut Note,
}

unsafe extern "C" {
    // The class of blocks that have to be copied to be kept.
    static _NSConcreteStackBlock: [usize; 32];
}

/// Show a system notification. macOS itself shows none while Kubbur is the frontmost app, so a
/// background tab then only gets its title mark. False when that cannot work, so the caller can do something else.
pub fn notify(title: &str, body: &str) -> bool {
    static DESCRIPTOR: [usize; 2] = [0, size_of::<Block>()];
    // SAFETY: as documented. The block has the types it is called with, and gets a note of its own.
    unsafe {
        // UNUserNotificationCenter throws an exception without a bundle identifier (`cargo run`).
        let bundle: Option<Obj> = msg![class(c"NSBundle"), c"mainBundle"];
        let name: Option<Obj> = msg![bundle.as_ref(), c"bundleIdentifier"];
        if name.is_none() {
            return false;
        }
        // Asking every time is how it is meant to be used: the system only shows its prompt the
        // first time and then calls the handler at once, on some other thread, with the answer.
        let handler = Block {
            class: (&raw const _NSConcreteStackBlock).cast(),
            flags: 0,
            reserved: 0,
            call: answered,
            descriptor: &DESCRIPTOR,
            note: Box::into_raw(Box::new(Note { title: title.into(), body: body.into() })),
        };
        let center: Option<Obj> = msg![class(c"UNUserNotificationCenter"), c"currentNotificationCenter"];
        // UNAuthorizationOptionSound | UNAuthorizationOptionAlert
        let options = 2usize | 4;
        let handler = (&raw const handler).cast::<c_void>();
        let _: () = msg![center.as_ref(), c"requestAuthorizationWithOptions:completionHandler:", options, handler];
    }
    true
}

unsafe extern "C" fn answered(block: *const Block, granted: i8, _error: Id) {
    // SAFETY: made in `notify`, and this is the one call.
    let note = unsafe { Box::from_raw((*block).note) };
    if granted != 0 {
        pool(|| post(&note));
    }
}

fn post(note: &Note) {
    let id = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    // SAFETY: UNMutableNotificationContent, UNNotificationRequest and the centre are used as documented.
    unsafe {
        let content = Obj::own(msg![class(c"UNMutableNotificationContent"), c"new"]);
        let _: () = msg![content.as_ref(), c"setTitle:", string(&note.title)];
        let _: () = msg![content.as_ref(), c"setBody:", string(&note.body)];
        let sound: Option<Obj> = msg![class(c"UNNotificationSound"), c"defaultSound"];
        let _: () = msg![content.as_ref(), c"setSound:", sound.as_ref()];
        let request: Option<Obj> = msg![
            class(c"UNNotificationRequest"),
            c"requestWithIdentifier:content:trigger:",
            string(&format!("kubbur-{id}")),
            content.as_ref(),
            None::<&Obj>,
        ];
        let center: Option<Obj> = msg![class(c"UNUserNotificationCenter"), c"currentNotificationCenter"];
        msg![center.as_ref(), c"addNotificationRequest:withCompletionHandler:", request.as_ref(), None::<&Obj>]
    }
}
