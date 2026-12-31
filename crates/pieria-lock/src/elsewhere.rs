//! Systems and processors the lock isn't written for: nothing is locked, and nothing says it is.

use std::convert::Infallible;
use std::io;

use crate::{Act, Files, Lock};

/// No file can be locked here.
pub fn files_can_be_locked() -> bool {
    false
}

/// Locks nothing.
pub fn enter(_: &Files) -> Lock {
    Lock::default()
}

/// Ends this process with `status`.
pub fn end(status: u8) -> ! {
    std::process::exit(status.into())
}

/// Nothing to say to the drivers here.
pub fn keep_no_driver_caches() {}

/// Needed only where files are locked: here there is none.
#[derive(Debug)]
pub struct Helper(Infallible);

impl Helper {
    /// Always refused.
    pub fn start(_: Vec<Act>) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Never called, as none starts.
    pub fn act(&mut self, _: &Act) -> Option<io::Result<()>> {
        match self.0 {}
    }
}
