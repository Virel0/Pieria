//! What the `pieria` command locks itself in with before it reads a file
//! (`docs/decisions/locked-in.md`): on Linux, Landlock for the files and a seccomp filter for
//! sockets, programs and the calls that go round either. Neither needs root or a capability.
//!
//! **This is for a process of Pieria's own, not for a library's caller:** a lock holds the whole
//! thread that takes it and everything it starts, for good, so an app that called this would lock
//! itself. No other crate of Pieria's calls it; the command does, on its one thread, before it
//! starts another.
//!
//! [`enter`] takes the lock and says which parts are on ([`Lock`]), from trying them, not from what
//! the kernel says it has. Where a part is missing (an older kernel, another system or processor,
//! a container that refuses it) the rest still goes on.
//!
//! Landlock allows a new file, a rename or a removal by folder, not by name. A job that writes one
//! file, and renames or removes it at the end, would so need that right over everything beside it.
//! It has a [`Helper`] instead: a process split off before the lock, which reads no media and does
//! only the few things it was given, asked for by their number.
//!
//! The calls to the kernel are in one module, `linux/sys.rs`, each `unsafe` block saying what makes it
//! sound. They are written from the kernel's documentation (`userspace-api/landlock`,
//! `userspace-api/seccomp_filter`), its manual pages and its interface headers.

#![deny(unsafe_code)]

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod elsewhere;
// Built into the tests everywhere: the filter is worked out in plain Rust, and a small
// interpreter runs it there.
#[cfg(any(
    test,
    all(
        target_os = "linux",
        target_pointer_width = "64",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "only Linux puts the filter in force")
)]
mod filter;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux;

use std::fs::File;
use std::path::PathBuf;

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub use elsewhere::{Helper, end, enter, files_can_be_locked, keep_no_driver_caches};
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use linux::{Helper, end, enter, files_can_be_locked, keep_no_driver_caches};

/// The files a locked process may still open, by path. A path that isn't there is passed over; a
/// folder stands for everything in it.
#[derive(Debug, Default)]
pub struct Files {
    /// Files already open, which may be opened again to read.
    pub open: Vec<File>,
    /// Files and folders to read.
    pub read: Vec<PathBuf>,
    /// Files to write, which must be there already: they can be read, written and emptied, but not
    /// made, renamed or removed.
    pub write: Vec<PathBuf>,
    /// Folders to write in: files are made, read, written, renamed and removed in them.
    pub folders: Vec<PathBuf>,
    /// Device files, and folders of them, to read, write and control (`ioctl`).
    pub devices: Vec<PathBuf>,
    /// Whether NVIDIA's CUDA library is loaded, which doesn't start without a socket within the
    /// machine and names for its threads. It can make that one kind and write those names (and what
    /// else this process may write of its own threads), and still reach nobody.
    pub cuda: bool,
}

/// Which parts of the lock are on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lock {
    /// Nothing this process runs can gain privileges (`no_new_privs`).
    pub no_new_privileges: bool,
    /// The version of Landlock's interface the files are locked with; `None` where they aren't:
    /// without Landlock, or where the files' own system would have them refused too.
    pub landlock: Option<u32>,
    /// No socket can be opened and no program or process started.
    pub calls: bool,
}

/// The first version of Landlock's interface that also refuses to empty a file (Linux 6.2).
const WHOLE_LANDLOCK: u32 = 3;

impl Lock {
    /// Whether files other than those allowed can't be opened, but may be emptied: Landlock before
    /// its third version can't refuse that.
    pub fn files_in_part(&self) -> bool {
        self.landlock.is_some_and(|abi| abi < WHOLE_LANDLOCK)
    }

    /// Whether every part is on.
    pub fn full(&self) -> bool {
        self.no_new_privileges
            && self.calls
            && self.landlock.is_some_and(|abi| abi >= WHOLE_LANDLOCK)
    }
}

/// Something a [`Helper`] does when asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Removes a file.
    Remove(PathBuf),
    /// Removes an empty folder.
    RemoveFolder(PathBuf),
    /// Renames a file within its folder, over what has the new name.
    Rename(PathBuf, PathBuf),
}
