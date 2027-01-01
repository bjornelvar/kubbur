//! The few things of the system that Rust's library does not have. As the C headers have them on
//! macOS, and on Linux with glibc; 64 bits only.

use std::ffi::{c_char, c_int, c_long, c_ulong, c_ushort, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

const MAC: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
type Flag = c_ulong;
#[cfg(not(target_os = "macos"))]
type Flag = std::ffi::c_uint;

#[repr(C)]
#[derive(Clone, Copy)]
struct Termios {
    input: Flag,
    output: Flag,
    control: Flag,
    local: Flag,
    #[cfg(not(target_os = "macos"))]
    line: u8,
    characters: [u8; if MAC { 20 } else { 32 }],
    speeds: [Flag; 2],
}

const IUTF8: Flag = 0x4000;
const TCIOFLUSH: c_int = if MAC { 3 } else { 2 };

/// Rows and columns, then the pixels across and down.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowSize {
    pub rows: c_ushort,
    pub columns: c_ushort,
    pub width: c_ushort,
    pub height: c_ushort,
}

const TIOCSCTTY: c_ulong = if MAC { 0x2000_7461 } else { 0x540e };
const TIOCSWINSZ: c_ulong = if MAC { 0x8008_7467 } else { 0x5414 };

pub const SIGHUP: c_int = 1;
pub const SIGKILL: c_int = 9;
/// Hang-up, interrupt, quit, alarm, terminate, and that a child has ended.
const SIGNALS: [c_int; 6] = [SIGHUP, 2, 3, 14, 15, if MAC { 20 } else { 17 }];

const F_SETFD: c_int = 2;
const FD_CLOEXEC: c_int = 1;
const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;

/// Seconds, and millionths of one.
#[repr(C)]
struct TimeVal {
    seconds: c_long,
    #[cfg(target_os = "macos")]
    micros: c_int,
    #[cfg(not(target_os = "macos"))]
    micros: c_long,
}

/// One bit for each descriptor.
#[repr(C, align(8))]
struct FdSet([u8; FD_SETSIZE / 8]);
const FD_SETSIZE: usize = 1024;

#[repr(C)]
struct Tm {
    seconds_to_daylight_saving: [c_int; 9],
    offset: c_long,
    zone: *const c_char,
}

#[allow(clashing_extern_declarations)]
unsafe extern "C" {
    fn openpty(main: *mut c_int, side: *mut c_int, name: *mut c_char, settings: *const Termios, size: *const WindowSize) -> c_int;
    fn tcgetattr(fd: c_int, settings: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, when: c_int, settings: *const Termios) -> c_int;
    fn tcgetpgrp(fd: c_int) -> c_int;
    fn tcflush(fd: c_int, queues: c_int) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    fn select(count: c_int, read: *mut FdSet, write: *mut FdSet, except: *mut FdSet, timeout: *mut TimeVal) -> c_int;
    fn flock(fd: c_int, how: c_int) -> c_int;
    fn dup2(from: c_int, to: c_int) -> c_int;
    fn setsid() -> c_int;
    fn chdir(dir: *const c_char) -> c_int;
    fn signal(signal: c_int, handler: *const c_void) -> *const c_void;
    #[link_name = "kill"]
    fn kill_(process: c_int, signal: c_int) -> c_int;
    fn localtime_r(time: *const c_long, out: *mut Tm) -> *mut Tm;
}

fn check(result: c_int) -> std::io::Result<c_int> {
    if result < 0 { Err(std::io::Error::last_os_error()) } else { Ok(result) }
}

/// Sends a signal to a process, or to a group with its number negated. False if there is none.
pub fn kill(process: i32, signal: i32) -> bool {
    // SAFETY: takes numbers only.
    unsafe { kill_(process, signal) == 0 }
}

/// Starts a session of its own for the process, away from the terminal it was started from. Allowed
/// between fork and exec.
pub fn new_session() -> std::io::Result<()> {
    // SAFETY: takes nothing.
    check(unsafe { setsid() }).map(drop)
}

/// Goes to a folder if it is there. Allowed between fork and exec.
pub fn enter(dir: &std::ffi::CStr) {
    // SAFETY: a string that ends in zero.
    unsafe { chdir(dir.as_ptr()) };
}

/// Makes the terminal that is the standard input the one that signals from the keyboard come from,
/// and signals do what they do by themselves. For a new shell, between fork and exec.
pub fn take_terminal() -> std::io::Result<()> {
    // SAFETY: numbers only, and a null handler is the default one.
    unsafe {
        check(ioctl(0, TIOCSCTTY, 0 as c_int))?;
        for number in SIGNALS {
            signal(number, std::ptr::null());
        }
    }
    Ok(())
}

/// Both ends of a new terminal: ours and the shell's. Programs started later get neither.
pub fn open_terminal(size: WindowSize) -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (mut main, mut side) = (-1, -1);
    // SAFETY: valid pointers or null where nothing is wanted; the descriptors are new and nobody else's.
    unsafe {
        check(openpty(&mut main, &mut side, std::ptr::null_mut(), std::ptr::null(), &size))?;
        let ends = (OwnedFd::from_raw_fd(main), OwnedFd::from_raw_fd(side));
        for fd in [main, side] {
            check(fcntl(fd, F_SETFD, FD_CLOEXEC))?;
        }
        // Backspace removes a whole character where the system reads the line.
        if let Some(mut settings) = settings(main) {
            settings.input |= IUTF8;
            tcsetattr(main, 0, &settings);
        }
        Ok(ends)
    }
}

fn settings(fd: RawFd) -> Option<Termios> {
    // SAFETY: a zeroed one is valid to fill in.
    unsafe {
        let mut settings = std::mem::zeroed();
        (tcgetattr(fd, &mut settings) == 0).then_some(settings)
    }
}

/// Whether a program reads whole lines from the terminal without showing them.
#[cfg(any(target_os = "macos", test))]
pub fn hides_typing(terminal: &impl AsRawFd) -> bool {
    const ICANON: Flag = if MAC { 0x100 } else { 2 };
    const ECHO: Flag = 8;
    settings(terminal.as_raw_fd()).is_some_and(|s| s.local & (ICANON | ECHO) == ICANON)
}

pub fn set_size(terminal: &impl AsRawFd, size: WindowSize) -> std::io::Result<()> {
    // SAFETY: the request reads a window size.
    check(unsafe { ioctl(terminal.as_raw_fd(), TIOCSWINSZ, &size as *const WindowSize) }).map(drop)
}

/// The process group that what is typed goes to.
pub fn foreground(terminal: &impl AsRawFd) -> Option<i32> {
    // SAFETY: numbers only.
    Some(unsafe { tcgetpgrp(terminal.as_raw_fd()) }).filter(|group| *group > 1)
}

/// Throws away what has been written to the terminal and not read.
pub fn discard(terminal: &impl AsRawFd) {
    // SAFETY: numbers only.
    unsafe { tcflush(terminal.as_raw_fd(), TCIOFLUSH) };
}

/// Puts another file in place of one that is open.
pub fn replace(file: &impl AsRawFd, with: &impl AsRawFd) {
    // SAFETY: both are open.
    unsafe { dup2(with.as_raw_fd(), file.as_raw_fd()) };
}

/// Takes a file for this process alone, until it is closed. False if another has it.
pub fn lock(file: &impl AsRawFd) -> bool {
    // SAFETY: the descriptor is open.
    unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) == 0 }
}

/// Waits until one of two can be read, and says which can; neither when the time is up.
///
/// Uses select() because poll() has a history of not working on terminals on macOS.
pub fn wait(fds: [RawFd; 2], timeout: Option<std::time::Duration>) -> std::io::Result<[bool; 2]> {
    if fds.iter().any(|fd| *fd < 0 || *fd as usize >= FD_SETSIZE) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut set = FdSet([0; _]);
    let bit = |fd: RawFd| (fd as usize / 8, 1u8 << (fd % 8));
    for (byte, mask) in fds.map(bit) {
        set.0[byte] |= mask;
    }
    let mut timeout = timeout.map(|t| TimeVal { seconds: t.as_secs() as _, micros: t.subsec_micros() as _ });
    let timeout = timeout.as_mut().map_or(std::ptr::null_mut(), |t| t as *mut _);
    let null = std::ptr::null_mut;
    // SAFETY: the set has room for both, and the pointers are valid or null.
    let ready = check(unsafe { select(fds[0].max(fds[1]) + 1, &mut set, null(), null(), timeout) })?;
    Ok(fds.map(bit).map(|(byte, mask)| ready > 0 && set.0[byte] & mask != 0))
}

/// How many seconds the clock on the wall is ahead of UTC at a time in seconds since 1970.
pub fn clock_offset(time: i64) -> i64 {
    // SAFETY: both pointers are valid, and a zeroed one is valid to fill in.
    unsafe {
        let mut local = std::mem::zeroed();
        localtime_r(&(time as c_long), &mut local);
        local.offset as i64
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_terminal_has_the_size_it_was_given() {
        let size = WindowSize { rows: 21, columns: 83, width: 830, height: 420 };
        let (ours, its) = open_terminal(size).unwrap();
        let told = || {
            let out = Command::new("stty").arg("size").stdin(Stdio::from(its.try_clone().unwrap())).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(told(), "21 83\n");
        set_size(&ours, WindowSize { rows: 5, columns: 1000, ..size }).unwrap();
        assert_eq!(told(), "5 1000\n");
        // What is not a terminal has none.
        assert!(set_size(&File::open("/dev/null").unwrap(), size).is_err());
    }

    #[test]
    fn typing_is_hidden_only_where_lines_are_read_without_echo() {
        let (_ours, its) = open_terminal(WindowSize { rows: 2, columns: 2, width: 0, height: 0 }).unwrap();
        for (settings, hidden) in [("sane", false), ("-echo", true), ("echo", false), ("-echo -icanon", false)] {
            let out = Command::new("stty").args(settings.split(' ')).stdin(Stdio::from(its.try_clone().unwrap())).status().unwrap();
            assert!(out.success() && hides_typing(&its) == hidden, "{settings}");
        }
        assert!(!hides_typing(&File::open("/dev/null").unwrap()));
    }

    #[test]
    fn waiting_says_which_can_be_read() {
        let ((mut a, a_end), (mut b, b_end)) = (UnixStream::pair().unwrap(), UnixStream::pair().unwrap());
        let fds = [a_end.as_raw_fd(), b_end.as_raw_fd()];
        let now = || wait(fds, Some(Duration::ZERO)).unwrap();
        assert_eq!(now(), [false, false]);
        let start = Instant::now();
        assert_eq!(wait(fds, Some(Duration::from_millis(60))).unwrap(), [false, false]);
        assert!(start.elapsed() >= Duration::from_millis(50));
        b.write_all(b"x").unwrap();
        assert_eq!(wait(fds, None).unwrap(), [false, true]);
        a.write_all(b"x").unwrap();
        assert_eq!(now(), [true, true]);
        (&b_end).read_exact(&mut [0]).unwrap();
        assert_eq!(now(), [true, false]);
        // The other end is gone: there is something to read, which is the end.
        drop(b);
        assert_eq!(now(), [true, true]);
        assert!(wait([-1, 0], None).is_err() && wait([0, FD_SETSIZE as RawFd], None).is_err());
    }

    #[test]
    fn a_file_is_locked_for_one() {
        let path = std::env::temp_dir().join(format!("kubbur-lock-test-{}", std::process::id()));
        let open = || File::options().create(true).append(true).open(&path).unwrap();
        let (one, two) = (open(), open());
        assert!(lock(&one) && lock(&one) && !lock(&two));
        drop(one);
        assert!(lock(&two));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_clock_on_the_wall_is_at_most_a_day_ahead() {
        for time in [0, 1_700_000_000, 4_000_000_000, -1_000_000_000] {
            let offset = clock_offset(time);
            assert!(offset.abs() <= 26 * 3600 && offset % 60 == 0 || time < 0, "{time}: {offset}");
        }
    }

    #[test]
    fn a_signal_reaches_a_process_once() {
        let mut child = Command::new("sleep").arg("50").spawn().unwrap();
        let id = child.id() as i32;
        assert!(kill(id, 0) && kill(id, SIGKILL));
        assert!(!child.wait().unwrap().success());
        assert!(!kill(id, 0));
    }
}
