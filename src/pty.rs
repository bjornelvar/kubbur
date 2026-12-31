//! A shell in a terminal of its own.

use std::ffi::CString;
use std::fs::File;
use std::io::{Error, Result};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

use crate::sys::{self, WindowSize};
use crate::term::Size;

pub struct Pty {
    pub file: File,
    child: Child,
}

impl Pty {
    /// Starts it in `dir`, or where we are if that has gone meanwhile.
    pub fn open(mut command: Command, dir: &Path, size: Size, cell: (u16, u16)) -> Result<Self> {
        let (ours, its) = sys::open_terminal(window_size(size, cell))?;
        command.stdin(its.try_clone()?).stdout(its.try_clone()?).stderr(its);
        let dir = CString::new(dir.as_os_str().as_bytes()).ok();
        // SAFETY: only calls that are allowed between fork and exec, and no memory is asked for.
        unsafe {
            command.pre_exec(move || {
                sys::new_session()?;
                sys::take_terminal()?;
                if let Some(dir) = &dir {
                    sys::enter(dir);
                }
                Ok(())
            });
        }
        match command.spawn() {
            Ok(child) => Ok(Self { file: ours.into(), child }),
            Err(e) => {
                let program = command.get_program().to_string_lossy();
                Err(Error::new(e.kind(), format!("Failed to spawn command '{program}': {e}")))
            },
        }
    }

    pub fn resize(&self, size: Size, cell: (u16, u16)) {
        if let Err(e) = sys::set_size(&self.file, window_size(size, cell)) {
            crate::error!("could not tell the shell the window's size: {e}");
        }
    }

    pub fn id(&self) -> i32 {
        self.child.id() as i32
    }

    pub fn hang_up(&self) {
        sys::kill(self.id(), sys::SIGHUP);
    }

    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // Once it has been waited for, the number may be another's.
        if !self.has_ended() {
            self.hang_up();
            let _ = self.child.wait();
        }
    }
}

fn window_size(size: Size, cell: (u16, u16)) -> WindowSize {
    let (rows, columns) = (size.rows as u16, size.columns as u16);
    WindowSize { rows, columns, width: columns.wrapping_mul(cell.0), height: rows.wrapping_mul(cell.1) }
}
