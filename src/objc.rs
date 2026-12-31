//! Talking to Objective-C: messages, objects that are counted, and classes of our own.
//!
//! `msg![object, c"doThis:with:", a, b]` is `[object doThis:a with:b]`. The compiler cannot check it:
//! the arguments and the result have to be of the types the method is documented to have. So a
//! number is always written with its type, and whole numbers of 32 bits are left out, as those
//! are what a number without one would become.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

/// An object, a class, a selector or nil, not counted.
pub type Id = *mut c_void;

/// A function in C, whatever it takes.
type Function = unsafe extern "C" fn();

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    fn objc_getClass(name: *const c_char) -> Id;
    fn objc_getProtocol(name: *const c_char) -> Id;
    fn objc_retain(object: Id) -> Id;
    fn objc_release(object: Id);
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_allocateClassPair(parent: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(class: Id);
    fn class_addMethod(class: Id, selector: Id, method: *const c_void, types: *const c_char) -> bool;
    fn class_addProtocol(class: Id, protocol: Id) -> bool;
    fn class_addIvar(class: Id, name: *const c_char, size: usize, alignment: u8, types: *const c_char) -> bool;
    fn object_setInstanceVariable(object: Id, name: *const c_char, value: *mut c_void) -> Id;
    fn object_getInstanceVariable(object: Id, name: *const c_char, value: *mut *mut c_void) -> Id;
}

// Its classes are looked up by name.
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(allocator: Id, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Id;
}

/// An object kept alive for as long as this is.
pub struct Obj(NonNull<c_void>);

impl Obj {
    /// One that is ours already, from a method named new, init, copy or create.
    ///
    /// # Safety
    /// `id` is such an object, or nil.
    pub unsafe fn own(id: Id) -> Option<Self> {
        NonNull::new(id).map(Self)
    }

    /// Any other.
    ///
    /// # Safety
    /// `id` is an object, or nil.
    pub unsafe fn keep(id: Id) -> Option<Self> {
        // SAFETY: nil is fine.
        unsafe { Self::own(objc_retain(id)) }
    }

    pub fn id(&self) -> Id {
        self.0.as_ptr()
    }
}

impl Clone for Obj {
    fn clone(&self) -> Self {
        // SAFETY: it is an object, and the new one counts for itself.
        unsafe { objc_retain(self.id()) };
        Self(self.0)
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        // SAFETY: counted once when this was made.
        unsafe { objc_release(self.id()) }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

/// Part of a text, in UTF-16 units.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Range {
    pub start: usize,
    pub len: usize,
}

/// What can be sent along, and what it is on the way.
pub trait Arg {
    type Raw;
    fn raw(&self) -> Self::Raw;
}

/// What can come back.
pub trait Answer {
    type Raw;
    /// # Safety
    /// `raw` came from a method that returns this.
    unsafe fn from_raw(raw: Self::Raw) -> Self;
}

macro_rules! as_they_are {
    ($($type:ty)*) => { $(
        impl Arg for $type {
            type Raw = $type;
            fn raw(&self) -> $type {
                *self
            }
        }
        impl Answer for $type {
            type Raw = $type;
            unsafe fn from_raw(raw: $type) -> $type {
                raw
            }
        }
    )* };
}
as_they_are!(Id *mut Id *const c_void usize isize u16 i16 f32 f64 Point Size Rect);

impl Arg for bool {
    type Raw = bool;
    fn raw(&self) -> bool {
        *self
    }
}

impl Arg for Obj {
    type Raw = Id;
    fn raw(&self) -> Id {
        self.id()
    }
}

impl<T: Arg> Arg for &T {
    type Raw = T::Raw;
    fn raw(&self) -> T::Raw {
        (*self).raw()
    }
}

impl Arg for Option<&Obj> {
    type Raw = Id;
    fn raw(&self) -> Id {
        self.map_or(null_mut(), Obj::id)
    }
}

impl Answer for () {
    type Raw = ();
    unsafe fn from_raw(_: ()) {}
}

impl Answer for bool {
    // On an Intel Mac it is a number, and any but 0 is yes.
    type Raw = i8;
    unsafe fn from_raw(raw: i8) -> bool {
        raw != 0
    }
}

/// Not ours, so it is kept.
impl Answer for Option<Obj> {
    type Raw = Id;
    unsafe fn from_raw(raw: Id) -> Self {
        // SAFETY: an object or nil, says the caller.
        unsafe { Obj::keep(raw) }
    }
}

pub trait Args {
    /// # Safety
    /// See `send`.
    unsafe fn call<R>(self, function: Function, to: Id, selector: Id) -> R;
}

macro_rules! args {
    ($($name:ident)*) => {
        #[allow(non_snake_case)]
        impl<$($name: Arg),*> Args for ($($name,)*) {
            unsafe fn call<R>(self, function: Function, to: Id, selector: Id) -> R {
                let ($($name,)*) = &self;
                // SAFETY: called as what the method is, says the caller.
                unsafe {
                    let function: unsafe extern "C" fn(Id, Id $(, $name::Raw)*) -> R = std::mem::transmute(function);
                    function(to, selector $(, $name.raw())*)
                }
            }
        }
    };
}
args!();
args!(A);
args!(A B);
args!(A B C);
args!(A B C D);
args!(A B C D E F G H I);
args!(A B C D E F G H I J);
args!(A B C D E F G H I J K);

/// What `msg!` does.
///
/// # Safety
/// The object has the method, with these arguments and this result.
pub unsafe fn send<R: Answer>(to: impl Arg<Raw = Id>, selector: Id, args: impl Args) -> R {
    #[cfg(target_arch = "x86_64")]
    // Anything over 16 bytes comes back through memory there, which has a function of its own.
    let function = if size_of::<R::Raw>() > 16 { objc_msgSend_stret as Function } else { objc_msgSend as Function };
    #[cfg(not(target_arch = "x86_64"))]
    let function = objc_msgSend as Function;
    // SAFETY: says the caller.
    unsafe { R::from_raw(args.call(function, to.raw(), selector)) }
}

/// The name of a method, looked up the first time.
pub struct Selector(&'static CStr, AtomicPtr<c_void>);

impl Selector {
    pub const fn new(name: &'static CStr) -> Self {
        Self(name, AtomicPtr::new(null_mut()))
    }

    pub fn get(&self) -> Id {
        let known = self.1.load(Ordering::Relaxed);
        if !known.is_null() {
            return known;
        }
        let found = selector(self.0);
        self.1.store(found, Ordering::Relaxed);
        found
    }
}

pub fn selector(name: &CStr) -> Id {
    // SAFETY: a string that ends.
    unsafe { sel_registerName(name.as_ptr()) }
}

macro_rules! msg {
    ($to:expr, $name:literal $(, $arg:expr)* $(,)?) => {{
        static SELECTOR: $crate::objc::Selector = $crate::objc::Selector::new($name);
        $crate::objc::send($to, SELECTOR.get(), ($($arg,)*))
    }};
}
pub(crate) use msg;

pub fn class(name: &CStr) -> Id {
    // SAFETY: a string that ends. nil if there is none, which every message goes into without a word.
    unsafe { objc_getClass(name.as_ptr()) }
}

/// Where the objects of our own classes keep their state.
const STATE: &CStr = c"state";

/// Makes a class. Methods come with their name and types, as the compiler's @encode has them.
///
/// # Safety
/// The methods are functions of those types: the object, the selector, then the arguments.
pub unsafe fn new_class(name: &CStr, parent: &CStr, protocols: &[&CStr], methods: &[(&CStr, &CStr, *const c_void)]) -> Id {
    // SAFETY: strings that end, and a class is changed only before anything can use it.
    unsafe {
        let new = objc_allocateClassPair(class(parent), name.as_ptr(), 0);
        assert!(!new.is_null(), "{name:?} exists");
        for (name, types, method) in methods {
            class_addMethod(new, selector(name), *method, types.as_ptr());
        }
        class_addIvar(new, STATE.as_ptr(), size_of::<Id>(), align_of::<Id>().ilog2() as u8, c"^v".as_ptr());
        for protocol in protocols {
            class_addProtocol(new, objc_getProtocol(protocol.as_ptr()));
        }
        objc_registerClassPair(new);
        new
    }
}

/// Gives an object of one of our classes something to keep.
///
/// # Safety
/// It is one. What it kept until now is not freed.
pub unsafe fn set_state(object: &Obj, state: *mut c_void) {
    // SAFETY: says the caller.
    unsafe { object_setInstanceVariable(object.id(), STATE.as_ptr(), state) };
}

/// What it keeps, null at first.
///
/// # Safety
/// It is an object of one of our classes.
pub unsafe fn state(object: Id) -> *mut c_void {
    let mut state = null_mut();
    // SAFETY: says the caller.
    unsafe { object_getInstanceVariable(object, STATE.as_ptr(), &mut state) };
    state
}

/// Lets go of what methods returned on the way when `run` is done. Without it that is when the
/// app gets its next event, which may be long after.
pub fn pool<T>(run: impl FnOnce() -> T) -> T {
    struct Pool(*mut c_void);
    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: pushed below, and pools are popped in the opposite order.
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }
    // SAFETY: popped when this returns.
    let _pool = Pool(unsafe { objc_autoreleasePoolPush() });
    run()
}

/// An NSString, which is a CFString too.
pub fn string(text: &str) -> Obj {
    const UTF_8: u32 = 0x0800_0100;
    // SAFETY: the bytes are copied, and what this creates is ours.
    let string = unsafe { Obj::own(CFStringCreateWithBytes(null_mut(), text.as_ptr(), text.len() as isize, UTF_8, 0)) };
    string.expect("text is always valid")
}

/// The text of an NSString. Empty for one that has no meaning, such as half a pair.
///
/// # Safety
/// `string` is one.
pub unsafe fn text(string: &Obj) -> String {
    const UTF_8: usize = 4;
    // SAFETY: the bytes live as long as the pool around this, and are copied.
    pool(|| unsafe {
        let bytes: *const c_void = msg![string, c"UTF8String"];
        if bytes.is_null() {
            return String::new();
        }
        let len: usize = msg![string, c"lengthOfBytesUsingEncoding:", UTF_8];
        String::from_utf8_lossy(std::slice::from_raw_parts(bytes.cast(), len)).into_owned()
    })
}

/// What is in an NSArray.
///
/// # Safety
/// `array` is one.
pub unsafe fn list(array: &Obj) -> Vec<Obj> {
    // SAFETY: every index is below the count.
    unsafe {
        let count: usize = msg![array, c"count"];
        (0..count).filter_map(|i| msg![array, c"objectAtIndex:", i]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn half(_: Id, _: Id, of: Rect) -> Rect {
        Rect { origin: of.origin, size: Size { width: of.size.width / 2.0, height: of.size.height / 2.0 } }
    }

    unsafe extern "C" fn add(_: Id, _: Id, a: f64, b: usize, c: bool) -> f64 {
        a + b as f64 + c as u8 as f64
    }

    #[test]
    fn messages_carry_what_they_are_given() {
        unsafe {
            for sample in ["", "halló\0þar 🦀", "a\u{301}"] {
                assert_eq!(text(&string(sample)), sample);
            }
            // Numbers, points, rectangles and yes or no, there and back.
            let methods = [
                (c"half:", c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{CGRect={CGPoint=dd}{CGSize=dd}}", half as *const c_void),
                (c"add:to:and:", c"d@:dQB", add as *const c_void),
            ];
            let class = new_class(c"KubburTest", c"NSObject", &[], &methods);
            let object = Obj::own(msg![class, c"new"]).unwrap();
            let rect = Rect { origin: Point { x: 1.0, y: 2.0 }, size: Size { width: 30.0, height: 40.0 } };
            let small: Rect = msg![&object, c"half:", rect];
            assert_eq!(small, Rect { size: Size { width: 15.0, height: 20.0 }, ..rect });
            let sum: f64 = msg![&object, c"add:to:and:", 0.5f64, 2usize, true];
            assert_eq!(sum, 3.5);
            let (yes, no): (bool, bool) =
                (msg![&object, c"respondsToSelector:", selector(c"half:")], msg![&object, c"respondsToSelector:", selector(c"nope")]);
            assert!(yes && !no);
            // What an object of ours keeps.
            assert!(state(object.id()).is_null());
            set_state(&object, class);
            assert_eq!(state(object.id()), class);
        }
    }

    #[test]
    fn objects_live_as_long_as_they_are_held() {
        let count = |object: &Obj| -> usize { unsafe { msg![object, c"retainCount"] } };
        let object = pool(|| unsafe {
            let object = Obj::own(msg![class(c"NSObject"), c"new"]).unwrap();
            let same: Option<Obj> = msg![&object, c"self"];
            assert_eq!((count(&object), same.unwrap().id()), (2, object.id()));
            object
        });
        assert_eq!(count(&object), 1);
        let other = object.clone();
        assert_eq!(count(&object), 2);
        drop(object);
        assert_eq!(count(&other), 1);
        let array: Option<Obj> = unsafe { msg![class(c"NSArray"), c"arrayWithObject:", &other] };
        assert!(unsafe { list(&array.unwrap()) }.iter().map(Obj::id).eq([other.id()]));
    }
}
