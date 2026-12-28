//! Native window tabs. AppKit does the work: tabs can be reordered, dragged out
//! into their own window and dropped back into another one.

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSColor, NSEventModifierFlags, NSMenu, NSMenuItem, NSPasteboard, NSPasteboardTypeString, NSView, NSWindow,
    NSWindowOrderingMode,
};
use objc2_foundation::{NSBundle, NSString};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: winit keeps the view alive for as long as the window we borrow.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// Gives the title bar the theme's background, without a line below it.
pub fn blend_title_bar(window: &Window, background: [u8; 3]) {
    let Some(window) = ns_window(window) else { return };
    let [r, g, b] = background.map(|v| v as f64 / 255.0);
    window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)));
    // SAFETY: a plain setter; 1 is NSTitlebarSeparatorStyleNone.
    unsafe { msg_send![&*window, setTitlebarSeparatorStyle: 1isize] }
}

/// The name on the tab, where there is less room than in the title bar.
pub fn set_tab_title(window: &Window, title: &str) {
    let Some(window) = ns_window(window) else { return };
    // SAFETY: NSWindow.tab is an NSWindowTab, whose title is a string.
    unsafe {
        let tab: Retained<AnyObject> = msg_send![&*window, tab];
        let _: () = msg_send![&*tab, setTitle: &*NSString::from_str(title)];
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
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(main) = app.mainMenu() else { return };
    let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("Window"));
    let command = NSEventModifierFlags::Command;
    let items = [
        ("Minimize", sel!(performMiniaturize:), "m", command),
        ("Zoom", sel!(performZoom:), "", NSEventModifierFlags::empty()),
        ("Enter Full Screen", sel!(toggleFullScreen:), "f", command | NSEventModifierFlags::Control),
    ];
    for (title, action, key, mask) in items {
        // SAFETY: each selector is an NSWindow action taking a sender.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
        if !key.is_empty() {
            item.setKeyEquivalentModifierMask(mask);
        }
        menu.addItem(&item);
    }
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    main.addItem(&item);
    app.setWindowsMenu(Some(&menu));
}

/// Put `child` in the same tab bar as `parent`, right after it.
pub fn add_tab(parent: &Window, child: &Window) {
    if let (Some(parent), Some(child)) = (ns_window(parent), ns_window(child)) {
        parent.addTabbedWindow_ordered(&child, NSWindowOrderingMode::Above);
    }
}

/// Which of `windows` share a tab bar: indices into `windows`, groups in order of their first
/// window, each group in tab order. A window without a tab bar is a group of one.
pub fn groups(windows: &[&Window]) -> Vec<Vec<usize>> {
    let ns: Vec<Option<Retained<NSWindow>>> = windows.iter().map(|w| ns_window(w)).collect();
    let index_of = |other: &NSWindow| ns.iter().position(|w| w.as_deref().is_some_and(|w| std::ptr::eq(w, other)));
    let mut done = vec![false; windows.len()];
    let mut groups = Vec::new();
    for first in 0..windows.len() {
        if done[first] {
            continue;
        }
        let mut group: Vec<usize> = ns[first]
            .as_ref()
            .and_then(|w| w.tabbedWindows())
            .map(|tabbed| tabbed.iter().filter_map(|w| index_of(&w)).filter(|i| !done[*i]).collect())
            .unwrap_or_default();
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

impl Clipboard {
    pub fn new() -> Result<Self, String> {
        Ok(Clipboard)
    }

    pub fn set_text(&mut self, text: String) -> Result<(), String> {
        let pasteboard = NSPasteboard::generalPasteboard();
        // SAFETY: a static string constant of AppKit.
        let kind = unsafe { NSPasteboardTypeString };
        // The pasteboard has to be cleared before new contents are written.
        pasteboard.clearContents();
        match pasteboard.setString_forType(&NSString::from_str(&text), kind) {
            true => Ok(()),
            false => Err("the pasteboard refused the text".into()),
        }
    }

    pub fn get_text(&mut self) -> Result<String, String> {
        // SAFETY: a static string constant of AppKit.
        let kind = unsafe { NSPasteboardTypeString };
        let text = NSPasteboard::generalPasteboard().stringForType(kind);
        text.map(|text| text.to_string()).ok_or_else(|| "no text on the pasteboard".into())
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

/// Show a system notification. macOS itself shows none while Kubbur is the frontmost app, so a
/// background tab then only gets its title mark. False when that cannot work, so the caller can do something else.
pub fn notify(title: &str, body: &str) -> bool {
    // UNUserNotificationCenter throws an exception without a bundle identifier (`cargo run`).
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return false;
    }
    let (title, body) = (title.to_string(), body.to_string());
    // Asking every time is how it is meant to be used: the system only shows its prompt the
    // first time and then calls the handler at once, on some other thread, with the answer.
    let handler = RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
        if granted.as_bool() {
            post(&title, &body);
        }
    });
    // SAFETY: both are UNUserNotificationCenter methods, called with the types they declare.
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        // UNAuthorizationOptionSound | UNAuthorizationOptionAlert
        let options: usize = 2 | 4;
        let _: () = msg_send![&*center, requestAuthorizationWithOptions: options, completionHandler: &*handler];
    }
    true
}

fn post(title: &str, body: &str) {
    let id = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    // SAFETY: UNMutableNotificationContent, UNNotificationRequest and the centre are used as
    // documented; `new` and `requestWith...` results are owned or autoreleased and retained by msg_send.
    unsafe {
        let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
        let _: () = msg_send![&*content, setTitle: &*NSString::from_str(title)];
        let _: () = msg_send![&*content, setBody: &*NSString::from_str(body)];
        let sound: Retained<AnyObject> = msg_send![class!(UNNotificationSound), defaultSound];
        let _: () = msg_send![&*content, setSound: &*sound];
        let request: Retained<AnyObject> = msg_send![
            class!(UNNotificationRequest),
            requestWithIdentifier: &*NSString::from_str(&format!("kubbur-{id}")),
            content: &*content,
            trigger: None::<&AnyObject>
        ];
        let center: Retained<AnyObject> = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        let done: Option<&Block<dyn Fn(*mut AnyObject)>> = None;
        let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: done];
    }
}
