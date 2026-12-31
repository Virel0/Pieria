//! The process that finishes a file for a locked one: split off before the lock and any input, it
//! waits to be asked, by number, for one of the few things it was given to do, and does nothing
//! else. It's locked too, and goes when the process it was split from does.

use std::fs;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::path::Path;

use super::{landlock, sys};
use crate::{Act, filter};

/// A process that does a locked one's [`Act`]s.
#[derive(Debug)]
pub struct Helper {
    acts: Vec<Act>,
    /// The number of the act wanted; closed to end the process.
    ask: Option<PipeWriter>,
    /// 0 for done, or the system's error number.
    answer: PipeReader,
    process: i32,
}

impl Helper {
    /// Splits off a process that can do `acts`, at most 256 of them. To be called before
    /// [`crate::enter`], on the process's only thread.
    pub fn start(acts: Vec<Act>) -> io::Result<Self> {
        let (asked, ask) = io::pipe()?;
        let (answer, answered) = io::pipe()?;
        match sys::fork()? {
            None => serve(&acts, asked, answered),
            Some(process) => Ok(Self {
                acts,
                ask: Some(ask),
                answer,
                process,
            }),
        }
    }

    /// Has `act` done, or gives `None` if it isn't one of those the process was given.
    pub fn act(&mut self, act: &Act) -> Option<io::Result<()>> {
        let n = u8::try_from(self.acts.iter().position(|a| a == act)?).ok()?;
        Some(self.ask(n))
    }

    fn ask(&mut self, n: u8) -> io::Result<()> {
        let ask = self.ask.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        ask.write_all(&[n])?;
        let mut error = [0; 4];
        self.answer.read_exact(&mut error)?;
        match i32::from_ne_bytes(error) {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error)),
        }
    }
}

impl Drop for Helper {
    /// Ends the process and waits for it, so none is left behind.
    fn drop(&mut self) {
        self.ask = None;
        sys::wait(self.process);
    }
}

/// What the split-off process does until its pipe closes.
fn serve(acts: &[Act], mut asked: PipeReader, mut answered: PipeWriter) -> ! {
    // Nothing else stays open: not the inputs, and not the standard streams, whose reader would
    // wait for this process too if the one it serves is stopped.
    if sys::keep_only(asked.as_raw_fd(), answered.as_raw_fd()).is_ok() {
        lock(acts);
        let mut n = [0];
        while asked.read_exact(&mut n).is_ok() {
            let done = match acts.get(usize::from(n[0])) {
                Some(Act::Remove(path)) => fs::remove_file(path),
                Some(Act::RemoveFolder(path)) => fs::remove_dir(path),
                Some(Act::Rename(from, to)) => fs::rename(from, to),
                None => Err(io::ErrorKind::InvalidInput.into()),
            };
            let error = done.map_or_else(|e| e.raw_os_error().unwrap_or(sys::EINVAL), |()| 0);
            if answered.write_all(&error.to_ne_bytes()).is_err() {
                break;
            }
        }
    }
    sys::exit()
}

/// Locks this process to renaming and removing in the folders `acts` name.
fn lock(acts: &[Act]) {
    let folders = acts.iter().map(|act| match act {
        Act::Remove(path) | Act::RemoveFolder(path) | Act::Rename(path, _) => folder(path),
    });
    let rules = landlock::finishing(folders);
    if sys::no_new_privileges().is_ok() {
        // It reads nothing that could turn it, so a part missing here is no reason to stop.
        let _ = rules.and_then(landlock::Rules::enforce);
        let _ = sys::filter_calls(&filter::program(&filter::HERE, std::process::id(), false));
    }
}

/// The folder `path` is in.
fn folder(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Path::new("."),
        Some(parent) => parent,
        None => path,
    }
}
