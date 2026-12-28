//! Native window tabs. AppKit does the work: tabs can be reordered, dragged out
//! into their own window and dropped back into another one.

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_app_kit::{NSView, NSWindow, NSWindowOrderingMode};
use objc2_foundation::{NSBundle, NSString};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: winit keeps the view alive for as long as the window we borrow.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// Put `child` in the same tab bar as `parent`, right after it.
pub fn add_tab(parent: &Window, child: &Window) {
    if let (Some(parent), Some(child)) = (ns_window(parent), ns_window(child)) {
        parent.addTabbedWindow_ordered(&child, NSWindowOrderingMode::Above);
    }
}

// Nothing else references the framework, and the classes below are looked up by name.
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

/// Show a system notification. False when that cannot work, so the caller can do something else.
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
