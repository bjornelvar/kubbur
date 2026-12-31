//! Windows on the Mac. What this does follows winit's macOS backend, which it replaced.
//!
//! One class, `KubburView`, is what fills a window, its delegate, and what text and files go to.

use std::cell::Cell;
use std::ffi::{CStr, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use super::{Event, Key, KeyPress, Mods, MouseButton, NamedKey, Pixels, Wheel, WindowEvent, WindowId, busy, done, draw, redraw, send, start};
use crate::objc::{self, Id, Obj, Point, Range, Rect, Size, class, list, msg, pool, string, text};

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: Id;
    fn CFRunLoopGetMain() -> Id;
    fn CFRunLoopWakeUp(run_loop: Id);
    fn CFRunLoopObserverCreate(
        allocator: Id, when: usize, repeats: u8, order: isize, call: extern "C" fn(Id, usize, Id), context: *const c_void,
    ) -> Id;
    fn CFRunLoopAddObserver(run_loop: Id, observer: Id, mode: Id);
}

// Part of the C library.
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_time(from: u64, nanoseconds: i64) -> u64;
    fn dispatch_after_f(when: u64, queue: *const c_void, context: *mut c_void, call: extern "C" fn(*mut c_void));
}

// The bits of an event's modifierFlags. Those for one side are not documented, but in IOLLEvent.h.
const SHIFT: usize = 1 << 17;
const CONTROL: usize = 1 << 18;
const OPTION: usize = 1 << 19;
const COMMAND: usize = 1 << 20;
const LEFT_OPTION: usize = 0x20;
const RIGHT_OPTION: usize = 0x40;

const NOWHERE: Range = Range { start: isize::MAX as usize, len: 0 };

/// Which Option key counts as Alt and does not compose characters.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OptionAsAlt {
    Left,
    Right,
    Both,
    None,
}

pub struct Window {
    window: Obj,
    view: Obj,
    state: Rc<State>,
}

/// Where the input method is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    /// Not in use: keys are keys.
    Ground,
    /// In the middle of something: keys are its own.
    Preedit,
    /// Just done, with a key that is not to be typed as well.
    Committed,
}

struct State {
    id: WindowId,
    mods: Cell<(Mods, (bool, bool))>,
    option_as_alt: Cell<OptionAsAlt>,
    input: Cell<Input>,
    /// What the input method is working on, in UTF-16 units.
    marked: Cell<usize>,
    /// A key is with the input method now.
    in_key: Cell<bool>,
    /// The input method had no use for it.
    unused: Cell<bool>,
    /// Where text goes, for the input method's own windows.
    area: Cell<Rect>,
    hand: Cell<bool>,
}

impl State {
    fn send(&self, event: WindowEvent) {
        send(Event::Window(self.id, event));
    }

    fn set_mods(&self, mods: Mods, sides: (bool, bool)) {
        if self.mods.replace((mods, sides)) != (mods, sides) {
            self.send(WindowEvent::Modifiers(mods, sides));
        }
    }

    /// From the flags every event has. Those of the keys themselves are not enough: they are
    /// missed while another app is in front.
    fn update_mods(&self, event: &Obj) {
        // SAFETY: an NSEvent.
        let flags = unsafe { msg![event, c"modifierFlags"] };
        self.set_mods(mods(flags), (flags & LEFT_OPTION != 0, flags & RIGHT_OPTION != 0));
    }
}

fn mods(flags: usize) -> Mods {
    let mut mods = Mods::empty();
    for (bit, flag) in [(SHIFT, Mods::SHIFT), (CONTROL, Mods::CONTROL), (OPTION, Mods::ALT), (COMMAND, Mods::SUPER)] {
        mods.set(flag, flags & bit != 0);
    }
    mods
}

fn app() -> Id {
    // SAFETY: as documented; there is one, for good.
    unsafe { msg![class(c"NSApplication"), c"sharedApplication"] }
}

/// Makes the loop go round, from any thread.
pub fn wake() {
    // SAFETY: a run loop can be woken from any thread.
    unsafe { CFRunLoopWakeUp(CFRunLoopGetMain()) }
}

pub fn run(app_events: impl FnMut(Event) + 'static) -> Result<(), String> {
    start(app_events);
    pool(|| {
        // SAFETY: as documented. The delegate and the observer are never let go of.
        unsafe {
            let methods: &[(&CStr, &CStr, *const c_void)] = &[
                (c"applicationDidFinishLaunching:", c"v@:@", launched as *const c_void),
                (c"applicationWillTerminate:", c"v@:@", terminating as *const c_void),
            ];
            let delegate: Id = msg![objc::new_class(c"KubburApp", c"NSObject", &[], methods), c"new"];
            let _: () = msg![app(), c"setDelegate:", delegate];
            // Last of all that is done before waiting, whatever the loop is busy with: menus and
            // resizing have modes of their own.
            const BEFORE_WAITING: usize = 1 << 5;
            let observer = CFRunLoopObserverCreate(null_mut(), BEFORE_WAITING, 1, isize::MAX, idle, null_mut());
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
            let _: () = msg![app(), c"run"];
        }
    });
    Ok(())
}

unsafe extern "C" fn launched(_: Id, _: Id, _: Id) {
    // SAFETY: as documented.
    unsafe {
        let bundle: Option<Obj> = msg![class(c"NSBundle"), c"mainBundle"];
        let name: Option<Obj> = msg![bundle.as_ref(), c"bundleIdentifier"];
        if name.is_none() {
            // Started from another terminal: it has to say that it is an app with windows.
            const REGULAR: isize = 0;
            let _: bool = msg![app(), c"setActivationPolicy:", REGULAR];
        }
        let _: () = msg![app(), c"activateIgnoringOtherApps:", true];
    }
    send(Event::Started);
}

unsafe extern "C" fn terminating(_: Id, _: Id, _: Id) {
    send(Event::Quitting);
}

extern "C" fn idle(_: Id, _: usize, _: Id) {
    pool(|| {
        send(Event::Wake);
        draw();
        if done() {
            // It stops after the next event, so there has to be one.
            // SAFETY: as documented; 15 is NSEventTypeApplicationDefined.
            unsafe {
                let _: () = msg![app(), c"stop:", None::<&Obj>];
                let event: Option<Obj> = msg![
                    class(c"NSEvent"),
                    c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
                    15usize, Point::default(), 0usize, 0.0f64, 0isize, None::<&Obj>, 0i16, 0isize, 0isize,
                ];
                msg![app(), c"postEvent:atStart:", event.as_ref(), true]
            }
        }
    });
}

impl Window {
    pub fn new(dark: bool) -> Result<Self, String> {
        static CLASS: Once = Once::new();
        CLASS.call_once(view_class);
        let state = Rc::new(State {
            id: WindowId::next(),
            mods: Cell::default(),
            option_as_alt: Cell::new(OptionAsAlt::None),
            input: Cell::new(Input::Ground),
            marked: Cell::new(0),
            in_key: Cell::new(false),
            unused: Cell::new(false),
            area: Cell::default(),
            hand: Cell::new(false),
        });
        // Titled, closable, miniaturizable and resizable; NSBackingStoreBuffered.
        let (style, buffered) = (1usize | 2 | 4 | 8, 2usize);
        let rect = Rect { origin: Point::default(), size: Size { width: 800.0, height: 600.0 } };
        // SAFETY: as documented. The view has a share of the state until the window is dropped.
        pool(|| unsafe {
            let new: Id = msg![class(c"NSWindow"), c"alloc"];
            let window = Obj::own(msg![new, c"initWithContentRect:styleMask:backing:defer:", rect, style, buffered, false]);
            let window = window.ok_or("macOS gave no window")?;
            // Closing it would let go of it once more than we do.
            let _: () = msg![&window, c"setReleasedWhenClosed:", false];
            let _: () = msg![&window, c"setTitle:", string("Kubbur")];
            let _: () = msg![&window, c"setAcceptsMouseMovedEvents:", true];
            let _: () = msg![&window, c"setTitlebarAppearsTransparent:", true];
            // Same identifier everywhere, so any tab can be dropped into any window.
            let _: () = msg![&window, c"setTabbingIdentifier:", string("kubbur")];
            let look = string(if dark { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" });
            let look: Option<Obj> = msg![class(c"NSAppearance"), c"appearanceNamed:", look];
            let _: () = msg![&window, c"setAppearance:", look.as_ref()];
            let _: () = msg![&window, c"center"];

            let new: Id = msg![class(c"KubburView"), c"alloc"];
            let view = Obj::own(msg![new, c"initWithFrame:", rect]).ok_or("macOS gave no view")?;
            objc::set_state(&view, Rc::into_raw(state.clone()).cast_mut().cast());
            // The view and not the window: that has the wrong size while it becomes a tab.
            let _: () = msg![&view, c"setPostsFrameChangedNotifications:", true];
            let center: Option<Obj> = msg![class(c"NSNotificationCenter"), c"defaultCenter"];
            let changed = string("NSViewFrameDidChangeNotification");
            let _: () = msg![center.as_ref(), c"addObserver:selector:name:object:", &view, objc::selector(c"frameChanged:"), changed, &view];
            let _: () = msg![&view, c"setWantsLayer:", true];
            let files: Option<Obj> = msg![class(c"NSArray"), c"arrayWithObject:", string(FILES)];
            let _: () = msg![&view, c"registerForDraggedTypes:", files.as_ref()];
            let _: () = msg![&window, c"setContentView:", &view];
            let _: () = msg![&window, c"setInitialFirstResponder:", &view];
            let _: () = msg![&window, c"setDelegate:", &view];
            Ok(Self { window, view, state })
        })
    }

    pub fn id(&self) -> WindowId {
        self.state.id
    }

    /// The NSWindow.
    pub fn ns(&self) -> &Obj {
        &self.window
    }

    /// The NSView that fills it.
    pub fn view(&self) -> &Obj {
        &self.view
    }

    pub fn set_title(&self, title: &str) {
        // SAFETY: as documented.
        unsafe { msg![&self.window, c"setTitle:", string(title)] }
    }

    /// Pixels in a point, 2 on every display Apple makes.
    pub fn scale(&self) -> f64 {
        // SAFETY: as documented.
        unsafe { msg![&self.window, c"backingScaleFactor"] }
    }

    pub fn size(&self) -> Pixels {
        size(&self.view, self.scale())
    }

    pub fn resize(&self, size: Pixels) {
        let scale = self.scale();
        let size = Size { width: size.width as f64 / scale, height: size.height as f64 / scale };
        // SAFETY: as documented.
        unsafe { msg![&self.window, c"setContentSize:", size] }
    }

    pub fn redraw(&self) {
        redraw(self.id());
    }

    /// The window may be gone by then.
    pub fn redraw_after(&self, wait: Duration) {
        extern "C" fn now(id: *mut c_void) {
            redraw(WindowId(id as usize));
        }
        // SAFETY: called on the main thread with the number of the window, which is no pointer.
        unsafe { dispatch_after_f(dispatch_time(0, wait.as_nanos() as i64), &raw const _dispatch_main_q, self.id().0 as *mut c_void, now) }
    }

    pub fn show(&self) {
        // SAFETY: as documented.
        unsafe { msg![&self.window, c"makeKeyAndOrderFront:", None::<&Obj>] }
    }

    pub fn focus(&self) {
        // SAFETY: as documented.
        unsafe {
            let (small, visible): (bool, bool) = (msg![&self.window, c"isMiniaturized"], msg![&self.window, c"isVisible"]);
            if visible && !small {
                let _: () = msg![app(), c"activateIgnoringOtherApps:", true];
                self.show();
            }
        }
    }

    /// Puts it a little down and to the right of another, so that both can be seen.
    pub fn step_aside(&self, from: &Window) {
        // SAFETY: as documented. The other way up from ours: y goes up from the bottom of the screen.
        unsafe {
            let frame: Rect = msg![&from.window, c"frame"];
            let corner = Point { x: frame.origin.x + 28.0, y: frame.origin.y + frame.size.height - 28.0 };
            msg![&self.window, c"setFrameTopLeftPoint:", corner]
        }
    }

    /// Whether the mouse pointer is a hand, as over a link.
    pub fn set_hand(&self, on: bool) {
        if self.state.hand.replace(on) != on {
            // SAFETY: as documented.
            unsafe { msg![&self.window, c"invalidateCursorRectsForView:", &self.view] }
        }
    }

    /// Where the cursor is, for what an input method shows next to it.
    pub fn set_input_area(&self, x: f64, y: f64, width: f64, height: f64) {
        let scale = self.scale();
        let area = Rect { origin: Point { x: x / scale, y: y / scale }, size: Size { width: width / scale, height: height / scale } };
        self.state.area.set(area);
        // SAFETY: as documented.
        unsafe {
            let context: Option<Obj> = msg![&self.view, c"inputContext"];
            msg![context.as_ref(), c"invalidateCharacterCoordinates"]
        }
    }

    /// Bounces the Dock icon once.
    pub fn call_attention(&self) {
        const INFORMATIONAL: usize = 10;
        // SAFETY: as documented.
        let _: isize = unsafe { msg![app(), c"requestUserAttention:", INFORMATIONAL] };
    }

    pub fn set_option_as_alt(&self, option_as_alt: OptionAsAlt) {
        self.state.option_as_alt.set(option_as_alt);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: as documented. The view gives back its share of the state, and looks before it uses it.
        pool(|| unsafe {
            let state = objc::state(self.view.id()).cast::<State>();
            objc::set_state(&self.view, null_mut());
            drop(Rc::from_raw(state));
            let _: () = msg![&self.window, c"setDelegate:", None::<&Obj>];
            let _: () = msg![&self.window, c"close"];
        });
        // This may be on behalf of the window itself, which has its close button to finish with:
        // it stays until AppKit is done with the event.
        // SAFETY: as documented.
        unsafe {
            let window: Id = msg![&self.window, c"retain"];
            let _: Id = msg![window, c"autorelease"];
        }
    }
}

fn size(view: &Obj, scale: f64) -> Pixels {
    // SAFETY: an NSView.
    let frame: Rect = unsafe { msg![view, c"frame"] };
    Pixels { width: (frame.size.width * scale).round() as u32, height: (frame.size.height * scale).round() as u32 }
}

/// The pasteboard's name for a list of paths.
const FILES: &str = "NSFilenamesPboardType";

fn view_class() {
    // Types as the compiler writes them: what comes back, the object, the selector, the arguments.
    let methods: &[(&CStr, &CStr, *const c_void)] = &[
        (c"isFlipped", c"B@:", yes as *const c_void),
        (c"acceptsFirstResponder", c"B@:", yes as *const c_void),
        (c"acceptsFirstMouse:", c"B@:@", yes as *const c_void),
        // Not documented. Without it Ctrl+Tab and Ctrl+Esc never come.
        (c"_wantsKeyDownForEvent:", c"B@:@", yes as *const c_void),
        // Without it the first key on a MacBook with a Touch Bar puts an error in the log.
        (c"touchBar", c"@@:", nothing as *const c_void),
        (c"resetCursorRects", c"v@:", reset_cursor as *const c_void),
        (c"drawRect:", c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}", draw_rect as *const c_void),
        (c"frameChanged:", c"v@:@", frame_changed as *const c_void),
        (c"keyDown:", c"v@:@", key_down as *const c_void),
        (c"flagsChanged:", c"v@:@", flags_changed as *const c_void),
        (c"mouseDown:", c"v@:@", mouse_down as *const c_void),
        (c"rightMouseDown:", c"v@:@", mouse_down as *const c_void),
        (c"otherMouseDown:", c"v@:@", mouse_down as *const c_void),
        (c"mouseUp:", c"v@:@", mouse_up as *const c_void),
        (c"rightMouseUp:", c"v@:@", mouse_up as *const c_void),
        (c"otherMouseUp:", c"v@:@", mouse_up as *const c_void),
        (c"mouseMoved:", c"v@:@", mouse_moved as *const c_void),
        (c"mouseDragged:", c"v@:@", mouse_moved as *const c_void),
        (c"rightMouseDragged:", c"v@:@", mouse_moved as *const c_void),
        (c"otherMouseDragged:", c"v@:@", mouse_moved as *const c_void),
        (c"scrollWheel:", c"v@:@", scroll_wheel as *const c_void),
        // NSTextInputClient
        (c"hasMarkedText", c"B@:", has_marked as *const c_void),
        (c"markedRange", c"{_NSRange=QQ}@:", marked_range as *const c_void),
        (c"selectedRange", c"{_NSRange=QQ}@:", selected_range as *const c_void),
        (c"setMarkedText:selectedRange:replacementRange:", c"v@:@{_NSRange=QQ}{_NSRange=QQ}", set_marked as *const c_void),
        (c"unmarkText", c"v@:", unmark as *const c_void),
        (c"validAttributesForMarkedText", c"@@:", attributes as *const c_void),
        (c"attributedSubstringForProposedRange:actualRange:", c"@@:{_NSRange=QQ}^{_NSRange=QQ}", substring as *const c_void),
        (c"characterIndexForPoint:", c"Q@:{CGPoint=dd}", index_at as *const c_void),
        (c"firstRectForCharacterRange:actualRange:", c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}", input_rect as *const c_void),
        (c"insertText:replacementRange:", c"v@:@{_NSRange=QQ}", insert as *const c_void),
        (c"doCommandBySelector:", c"v@::", command as *const c_void),
        // NSDraggingDestination
        (c"draggingEntered:", c"Q@:@", drag_entered as *const c_void),
        (c"prepareForDragOperation:", c"B@:@", yes as *const c_void),
        (c"performDragOperation:", c"B@:@", dropped as *const c_void),
        // NSWindowDelegate
        (c"windowShouldClose:", c"B@:@", should_close as *const c_void),
        (c"windowDidChangeBackingProperties:", c"v@:@", scale_changed as *const c_void),
        (c"windowDidBecomeKey:", c"v@:@", became_key as *const c_void),
        (c"windowDidResignKey:", c"v@:@", resigned_key as *const c_void),
        (c"windowDidChangeOcclusionState:", c"v@:@", occlusion_changed as *const c_void),
    ];
    // SAFETY: the functions below are of the types that are said above.
    unsafe { objc::new_class(c"KubburView", c"NSView", &[c"NSTextInputClient"], methods) };
}

/// The state of a view, unless its window is closed. A share of it: the window may be closed
/// while this is in use.
unsafe fn state(view: Id) -> Option<Rc<State>> {
    // SAFETY: a KubburView, whose state is one of these or null.
    unsafe {
        let state = objc::state(view).cast::<State>().cast_const();
        if state.is_null() {
            return None;
        }
        Rc::increment_strong_count(state);
        Some(Rc::from_raw(state))
    }
}

/// A view with its state, or back to AppKit. Both stay until the end of the method.
macro_rules! this {
    ($view:expr $(, $otherwise:expr)?) => {{
        // SAFETY: AppKit calls these with a KubburView.
        match unsafe { (Obj::keep($view), state($view)) } {
            (Some(view), Some(state)) => (view, state),
            _ => return $($otherwise)?,
        }
    }};
}

unsafe extern "C" fn yes(_: Id, _: Id) -> bool {
    true
}

unsafe extern "C" fn nothing(_: Id, _: Id) -> Id {
    null_mut()
}

unsafe extern "C" fn reset_cursor(view: Id, _: Id) {
    let (view, state) = this!(view);
    // SAFETY: as documented. Cursor rectangles may only be added here.
    unsafe {
        let cursor: Option<Obj> = match state.hand.get() {
            true => msg![class(c"NSCursor"), c"pointingHandCursor"],
            false => msg![class(c"NSCursor"), c"arrowCursor"],
        };
        let bounds: Rect = msg![&view, c"bounds"];
        msg![&view, c"addCursorRect:cursor:", bounds, cursor.as_ref()]
    }
}

/// AppKit wants it drawn now, as while the window is resized.
unsafe extern "C" fn draw_rect(view: Id, _: Id, _: Rect) {
    let (_view, state) = this!(view);
    if busy() {
        redraw(state.id);
    } else {
        state.send(WindowEvent::Redraw);
    }
}

unsafe extern "C" fn frame_changed(view: Id, _: Id, _: Id) {
    let (view, state) = this!(view);
    state.send(WindowEvent::Resized(size(&view, scale(&view))));
}

fn scale(view: &Obj) -> f64 {
    // SAFETY: a view. Its window can be nil while it is being put into it.
    unsafe {
        let window: Option<Obj> = msg![view, c"window"];
        window.map_or(1.0, |window| msg![&window, c"backingScaleFactor"])
    }
}

// --- keys --------------------------------------------------------------

/// First the input method gets the key. It calls the methods below: `set_marked` while it is in
/// the middle of something, `insert` with the text it made, and `command` for a key that is none
/// of its business.
unsafe extern "C" fn key_down(view: Id, _: Id, event: Id) {
    let (view, state) = this!(view);
    let before = state.input.get();
    state.unused.set(false);
    // SAFETY: an NSEvent of a key.
    let event = unsafe {
        let Some(event) = without_option(event, state.option_as_alt.get()) else { return };
        state.in_key.set(true);
        let events: Option<Obj> = msg![class(c"NSArray"), c"arrayWithObject:", &event];
        let _: () = msg![&view, c"interpretKeyEvents:", events.as_ref()];
        state.in_key.set(false);
        event
    };
    state.update_mods(&event);
    let taken = match state.input.get() {
        Input::Committed => {
            state.marked.set(0);
            state.input.set(Input::Ground);
            true
        },
        Input::Preedit => true,
        // Such as the Backspace that took the last of it away.
        Input::Ground => before != Input::Ground,
    };
    if taken && !state.unused.get() {
        return;
    }
    // SAFETY: an NSEvent of a key, whose characters are strings.
    let press = unsafe {
        let string = |found: Option<Obj>| found.map(|found| text(&found)).unwrap_or_default();
        let (code, flags): (u16, usize) = (msg![&event, c"keyCode"], msg![&event, c"modifierFlags"]);
        key_press(code, mods(flags), string(msg![&event, c"characters"]), string(msg![&event, c"charactersIgnoringModifiers"]))
    };
    if let Some(press) = press {
        state.send(WindowEvent::Key(press));
    }
}

unsafe extern "C" fn flags_changed(view: Id, _: Id, event: Id) {
    let (_view, state) = this!(view);
    // SAFETY: an NSEvent.
    if let Some(event) = unsafe { Obj::keep(event) } {
        state.update_mods(&event);
    }
}

/// The key event, with what the key types without Option if that one is to be Alt.
unsafe fn without_option(event: Id, option_as_alt: OptionAsAlt) -> Option<Obj> {
    // SAFETY: an NSEvent of a key, says the caller.
    unsafe {
        let flags: usize = msg![event, c"modifierFlags"];
        let alt = match option_as_alt {
            OptionAsAlt::Left => flags & LEFT_OPTION != 0,
            OptionAsAlt::Right => flags & RIGHT_OPTION != 0,
            OptionAsAlt::Both => flags & OPTION != 0,
            OptionAsAlt::None => false,
        };
        if !alt || flags & (CONTROL | COMMAND) != 0 {
            return Obj::keep(event);
        }
        let characters: Option<Obj> = msg![event, c"charactersIgnoringModifiers"];
        let (kind, at, time): (usize, Point, f64) = (msg![event, c"type"], msg![event, c"locationInWindow"], msg![event, c"timestamp"]);
        let (window, repeat, code): (isize, bool, u16) = (msg![event, c"windowNumber"], msg![event, c"isARepeat"], msg![event, c"keyCode"]);
        msg![
            class(c"NSEvent"),
            c"keyEventWithType:location:modifierFlags:timestamp:windowNumber:context:characters:charactersIgnoringModifiers:isARepeat:keyCode:",
            kind, at, flags, time, window, None::<&Obj>, characters.as_ref(), characters.as_ref(), repeat, code,
        ]
    }
}

/// What a key means. `plain` is what it would type without the modifiers, apart from Shift.
fn key_press(code: u16, mods: Mods, characters: String, plain: String) -> Option<KeyPress> {
    if let Some(key) = named(code) {
        return Some(KeyPress::named(key));
    }
    // With Ctrl it is a control character, and with Cmd that depends on the layout.
    let typed = if characters.is_empty() || mods.intersects(Mods::CONTROL | Mods::SUPER) { plain } else { characters };
    // Keys that type nothing, such as F21, come with a character AppKit made up for them.
    let nothing = typed.is_empty() || typed.starts_with(|c| ('\u{f700}'..='\u{f7ff}').contains(&c));
    (!nothing).then(|| KeyPress { key: Key::Character(typed.clone()), text: Some(typed) })
}

/// Keys that are the same on every keyboard, by the numbers in Carbon's Events.h.
fn named(code: u16) -> Option<NamedKey> {
    Some(match code {
        0x24 | 0x4c => NamedKey::Enter,
        0x30 => NamedKey::Tab,
        0x31 => NamedKey::Space,
        0x33 => NamedKey::Backspace,
        0x35 => NamedKey::Escape,
        0x72 => NamedKey::Insert,
        0x73 => NamedKey::Home,
        0x74 => NamedKey::PageUp,
        0x75 => NamedKey::Delete,
        0x77 => NamedKey::End,
        0x79 => NamedKey::PageDown,
        0x7b => NamedKey::ArrowLeft,
        0x7c => NamedKey::ArrowRight,
        0x7d => NamedKey::ArrowDown,
        0x7e => NamedKey::ArrowUp,
        _ => {
            const F: [u16; 20] = [
                0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f, 0x69, 0x6b, 0x71, 0x6a, 0x40, 0x4f, 0x50, 0x5a,
            ];
            NamedKey::F(F.iter().position(|f| *f == code)? as u8 + 1)
        },
    })
}

unsafe extern "C" fn has_marked(view: Id, _: Id) -> bool {
    let (_view, state) = this!(view, false);
    state.marked.get() > 0
}

unsafe extern "C" fn marked_range(view: Id, _: Id) -> Range {
    let (_view, state) = this!(view, NOWHERE);
    match state.marked.get() {
        0 => NOWHERE,
        len => Range { start: 0, len },
    }
}

unsafe extern "C" fn selected_range(_: Id, _: Id) -> Range {
    NOWHERE
}

/// The text of an NSString, or of an NSAttributedString.
unsafe fn plain_text(string: Id) -> String {
    // SAFETY: one or the other, says the caller.
    unsafe {
        let Some(given) = Obj::keep(string) else { return String::new() };
        let attributed: bool = msg![&given, c"isKindOfClass:", class(c"NSAttributedString")];
        let inside: Option<Obj> = if attributed { msg![&given, c"string"] } else { Some(given) };
        inside.map(|string| text(&string)).unwrap_or_default()
    }
}

unsafe extern "C" fn set_marked(view: Id, _: Id, string: Id, _selected: Range, _replaces: Range) {
    let (_view, state) = this!(view);
    // SAFETY: AppKit gives one of the two.
    let text = unsafe { plain_text(string) };
    state.marked.set(text.encode_utf16().count());
    state.input.set(if text.is_empty() { Input::Ground } else { Input::Preedit });
    state.send(WindowEvent::Preedit(text));
}

unsafe extern "C" fn unmark(view: Id, _: Id) {
    let (view, state) = this!(view);
    state.marked.set(0);
    // SAFETY: as documented.
    unsafe {
        let context: Option<Obj> = msg![&view, c"inputContext"];
        let _: () = msg![context.as_ref(), c"discardMarkedText"];
    }
    state.input.set(Input::Ground);
    state.send(WindowEvent::Preedit(String::new()));
}

unsafe extern "C" fn insert(view: Id, _: Id, string: Id, _replaces: Range) {
    let (_view, state) = this!(view);
    // SAFETY: AppKit gives one of the two.
    let text = unsafe { plain_text(string) };
    // A key that types itself is sent as a key. What comes without one is from elsewhere, such as
    // the window with emoji.
    let made = state.marked.get() > 0 || !state.in_key.get();
    if made && !text.is_empty() && !text.starts_with(char::is_control) {
        state.send(WindowEvent::Commit(text));
        state.marked.set(0);
        state.input.set(if state.in_key.get() { Input::Committed } else { Input::Ground });
    }
}

unsafe extern "C" fn command(view: Id, _: Id, _command: Id) {
    let (_view, state) = this!(view);
    // The Enter that ends a word in some input methods is not to run it as well.
    if state.input.get() == Input::Committed {
        return;
    }
    state.unused.set(true);
    if state.input.get() == Input::Preedit {
        state.input.set(Input::Ground);
    }
}

unsafe extern "C" fn attributes(_: Id, _: Id) -> Id {
    // SAFETY: as documented.
    unsafe { msg![class(c"NSArray"), c"array"] }
}

unsafe extern "C" fn substring(_: Id, _: Id, _: Range, _: *mut Range) -> Id {
    null_mut()
}

unsafe extern "C" fn index_at(_: Id, _: Id, _: Point) -> usize {
    0
}

unsafe extern "C" fn input_rect(view: Id, _: Id, _: Range, _: *mut Range) -> Rect {
    let (view, state) = this!(view, Rect::default());
    // SAFETY: as documented. It wants to know where on the screen.
    unsafe {
        let window: Option<Obj> = msg![&view, c"window"];
        let Some(window) = window else { return Rect::default() };
        let area: Rect = msg![&view, c"convertRect:toView:", state.area.get(), None::<&Obj>];
        msg![&window, c"convertRectToScreen:", area]
    }
}

// --- mouse -------------------------------------------------------------

/// Where the mouse is comes with every event: `mouseMoved:` is not sent while another window is in front.
fn mouse_at(view: &Obj, state: &State, event: &Obj) {
    // SAFETY: a view and an NSEvent of the mouse.
    let (at, size, held) = unsafe {
        let at: Point = msg![event, c"locationInWindow"];
        let at: Point = msg![view, c"convertPoint:fromView:", at, None::<&Obj>];
        let frame: Rect = msg![view, c"frame"];
        let held: usize = msg![class(c"NSEvent"), c"pressedMouseButtons"];
        (at, frame.size, held != 0)
    };
    let inside = at.x >= 0.0 && at.y >= 0.0 && at.x <= size.width && at.y <= size.height;
    if inside || held {
        state.update_mods(event);
        let scale = scale(view);
        state.send(WindowEvent::MouseMoved(at.x * scale, at.y * scale));
    }
}

unsafe extern "C" fn mouse_moved(view: Id, _: Id, event: Id) {
    let (view, state) = this!(view);
    // SAFETY: an NSEvent.
    if let Some(event) = unsafe { Obj::keep(event) } {
        mouse_at(&view, &state, &event);
    }
}

fn mouse_button(view: Id, event: Id, pressed: bool) {
    let (view, state) = this!(view);
    // SAFETY: an NSEvent.
    let Some(event) = (unsafe { Obj::keep(event) }) else { return };
    mouse_at(&view, &state, &event);
    state.update_mods(&event);
    // SAFETY: an NSEvent of the mouse.
    let number: isize = unsafe { msg![&event, c"buttonNumber"] };
    let button = match number {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        _ => return,
    };
    state.send(WindowEvent::MouseButton(button, pressed));
}

unsafe extern "C" fn mouse_down(view: Id, _: Id, event: Id) {
    mouse_button(view, event, true);
}

unsafe extern "C" fn mouse_up(view: Id, _: Id, event: Id) {
    mouse_button(view, event, false);
}

unsafe extern "C" fn scroll_wheel(view: Id, _: Id, event: Id) {
    let (view, state) = this!(view);
    // SAFETY: an NSEvent.
    let Some(event) = (unsafe { Obj::keep(event) }) else { return };
    mouse_at(&view, &state, &event);
    state.update_mods(&event);
    // SAFETY: an NSEvent of the wheel or a trackpad.
    let (y, precise): (f64, bool) = unsafe { (msg![&event, c"scrollingDeltaY"], msg![&event, c"hasPreciseScrollingDeltas"]) };
    state.send(WindowEvent::Wheel(if precise { Wheel::Pixels(y * scale(&view)) } else { Wheel::Lines(y) }));
}

// --- files dropped on the window ---------------------------------------

/// The paths being dragged, if it is files.
unsafe fn dragged(info: Id) -> Option<Vec<PathBuf>> {
    // SAFETY: an NSDraggingInfo, says the caller. The list is one of strings.
    unsafe {
        let pasteboard: Option<Obj> = msg![info, c"draggingPasteboard"];
        let files: Option<Obj> = msg![pasteboard.as_ref(), c"propertyListForType:", string(FILES)];
        Some(list(&files?).iter().map(|path| text(path).into()).collect())
    }
}

unsafe extern "C" fn drag_entered(_: Id, _: Id, info: Id) -> usize {
    const COPY: usize = 1;
    // SAFETY: what AppKit gives this method.
    if unsafe { dragged(info) }.is_some() { COPY } else { 0 }
}

unsafe extern "C" fn dropped(view: Id, _: Id, info: Id) -> bool {
    let (_view, state) = this!(view, false);
    // SAFETY: what AppKit gives this method.
    let Some(files) = (unsafe { dragged(info) }) else { return false };
    for file in files {
        state.send(WindowEvent::Dropped(file));
    }
    true
}

// --- the window --------------------------------------------------------

unsafe extern "C" fn should_close(view: Id, _: Id, _: Id) -> bool {
    let (_view, state) = this!(view, true);
    state.send(WindowEvent::CloseRequested);
    // The app does it, by dropping the window.
    false
}

unsafe extern "C" fn scale_changed(view: Id, _: Id, _: Id) {
    let (view, state) = this!(view);
    state.send(WindowEvent::ScaleChanged);
    state.send(WindowEvent::Resized(size(&view, scale(&view))));
}

unsafe extern "C" fn became_key(view: Id, _: Id, _: Id) {
    let (_view, state) = this!(view);
    state.send(WindowEvent::Focused(true));
}

unsafe extern "C" fn resigned_key(view: Id, _: Id, _: Id) {
    let (_view, state) = this!(view);
    // Letting go of Cmd after Cmd+Tab goes to another app.
    state.set_mods(Mods::empty(), (false, false));
    state.send(WindowEvent::Focused(false));
}

unsafe extern "C" fn occlusion_changed(view: Id, _: Id, _: Id) {
    let (view, state) = this!(view);
    const VISIBLE: usize = 1 << 1;
    // SAFETY: as documented.
    let now: usize = unsafe {
        let window: Option<Obj> = msg![&view, c"window"];
        msg![window.as_ref(), c"occlusionState"]
    };
    state.send(WindowEvent::Occluded(now & VISIBLE == 0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_what_they_type_or_have_a_name() {
        let press = |code, mods, characters: &str, plain: &str| key_press(code, mods, characters.into(), plain.into());
        let character = |c: &str| Some(KeyPress { key: Key::Character(c.into()), text: Some(c.into()) });
        let none = Mods::empty();
        assert_eq!(press(0, none, "a", "a"), character("a"));
        assert_eq!(press(0, Mods::SHIFT, "A", "A"), character("A"));
        // Option writes something else, and what Ctrl and Cmd make of it does not count.
        assert_eq!(press(0x1c, Mods::ALT, "{", "8"), character("{"));
        assert_eq!(press(8, Mods::CONTROL, "\x03", "c"), character("c"));
        assert_eq!(press(9, Mods::SUPER | Mods::ALT, "√", "v"), character("v"));
        assert_eq!(press(0x7e, none, "\u{f700}", "\u{f700}"), Some(KeyPress { key: Key::Named(NamedKey::ArrowUp), text: None }));
        assert_eq!(press(0x31, Mods::ALT, "\u{a0}", " ").unwrap().text.as_deref(), Some(" "));
        assert_eq!(press(0x7a, none, "\u{f704}", "\u{f704}").unwrap().key, Key::Named(NamedKey::F(1)));
        assert_eq!(press(0x5a, none, "", "").unwrap().key, Key::Named(NamedKey::F(20)));
        // F21, and a dead key.
        assert_eq!(press(0x6e, none, "\u{f718}", "\u{f718}"), None);
        assert_eq!(press(0x0e, Mods::ALT, "", ""), None);
    }

    #[test]
    fn modifiers_are_read_from_the_flags() {
        assert_eq!(mods(0), Mods::empty());
        // Caps Lock and the side of the key are in there too.
        assert_eq!(mods(1 << 16 | OPTION | LEFT_OPTION | 1 << 8), Mods::ALT);
        assert_eq!(mods(SHIFT | COMMAND | CONTROL), Mods::SHIFT | Mods::SUPER | Mods::CONTROL);
    }
}
