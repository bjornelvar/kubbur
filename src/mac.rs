//! Native window tabs. AppKit does the work: tabs can be reordered, dragged out
//! into their own window and dropped back into another one.

use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow, NSWindowOrderingMode};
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
