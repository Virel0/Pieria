//! The files a locked process may open, through Landlock (the kernel's
//! `userspace-api/landlock`): every right the running kernel's version of it knows is refused, then
//! given back for the paths named.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::sys::{self, Handled};
use crate::Files;

// The rights over files (`LANDLOCK_ACCESS_FS_*`), and the version of the interface each came with
// where that isn't the first.
const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const REMOVE_DIR: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_REG: u64 = 1 << 8;
/// Renaming or linking into another folder: version 2.
const REFER: u64 = 1 << 13;
/// Emptying or cutting a file short: version 3.
const TRUNCATE: u64 = 1 << 14;
/// Controlling a device: version 5.
const IOCTL_DEV: u64 = 1 << 15;
/// Connecting to a socket by its path: version 9.
const RESOLVE_UNIX: u64 = 1 << 16;

/// The first version's thirteen rights over files.
const FIRST: u64 = (1 << 13) - 1;

/// The rights a file that isn't a folder can be given.
const OF_FILES: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;

const READ: u64 = READ_FILE | READ_DIR;
const WRITE: u64 = READ_FILE | WRITE_FILE | TRUNCATE;
const MAKE: u64 = READ | WRITE | MAKE_REG | REMOVE_FILE;
const DEVICE: u64 = READ | WRITE_FILE | IOCTL_DEV;
/// What finishing a file takes in its folder, without a right to read or write one.
const FINISH: u64 = MAKE_REG | REMOVE_FILE | REMOVE_DIR;

/// `O_PATH`: a handle to name a file by, which neither reads it nor waits for it.
const O_PATH: i32 = 0o10_000_000;

/// Whether this kernel can lock files.
pub fn files_can_be_locked() -> bool {
    sys::landlock_version().is_some()
}

/// What version `abi` of the interface can refuse, as far as this module knows them.
fn handled(abi: u32) -> Handled {
    let since = |version: u32, rights: u64| if abi >= version { rights } else { 0 };
    Handled {
        files: FIRST
            | since(2, REFER)
            | since(3, TRUNCATE)
            | since(5, IOCTL_DEV)
            | since(9, RESOLVE_UNIX),
        // TCP's bind and connect, then UDP's bind and connect or send.
        network: since(4, 0b11) | since(10, 0b1100),
        // Abstract sockets, and signals, to processes outside.
        scoped: since(6, 0b11),
    }
}

/// Rules ready to be put in force.
pub(super) struct Rules {
    ruleset: OwnedFd,
    abi: u32,
    files: u64,
}

/// The rules that leave `files` alone, or `None` where the kernel has no Landlock.
pub(super) fn rules(files: &Files) -> Option<Rules> {
    let mut rules = Rules::new()?;
    for file in &files.open {
        rules.allow_open(file, READ);
    }
    let given = [
        (&files.read, READ),
        (&files.write, WRITE),
        (&files.folders, MAKE),
        (&files.devices, DEVICE),
    ];
    for (paths, rights) in given {
        paths.iter().for_each(|path| rules.allow(path, rights));
    }
    if files.cuda {
        rules.allow(Path::new("/proc/self/task"), WRITE);
    }
    Some(rules)
}

/// The rules for a process that only renames and removes files in `folders`.
pub(super) fn finishing<'a>(folders: impl Iterator<Item = &'a Path>) -> Option<Rules> {
    let mut rules = Rules::new()?;
    folders.for_each(|folder| rules.allow(folder, FINISH));
    Some(rules)
}

impl Rules {
    fn new() -> Option<Self> {
        let abi = sys::landlock_version()?;
        let handled = handled(abi);
        Some(Self {
            ruleset: sys::landlock_ruleset(&handled).ok()?,
            abi,
            files: handled.files,
        })
    }

    /// Gives `rights` back over `path`, if it's there: over all it holds if it's a folder. A path
    /// that can't be given stays refused.
    fn allow(&mut self, path: &Path, rights: u64) {
        if let Ok(file) = named(path) {
            self.allow_open(&file, rights);
        }
    }

    /// [`Rules::allow`] for a file already open.
    fn allow_open(&mut self, file: &File, rights: u64) {
        let folder = file.metadata().is_ok_and(|m| m.is_dir());
        let rights = rights & self.files & if folder { u64::MAX } else { OF_FILES };
        let _ = sys::landlock_allow(self.ruleset.as_fd(), file.as_fd(), rights);
    }

    /// Whether `files` can be opened under the rules. Landlock knows a file by the kernel's own
    /// record of it, and some file systems (that of a desktop's shared folders in a container, for
    /// one) make a new record each time a file is opened, so that it's never the one allowed. Tried
    /// on a thread, which ends with the rules it took.
    pub(super) fn hold_for(&self, files: &Files) -> bool {
        // The kernel's own files stay the same ones.
        let own = |path: &Path| path.starts_with("/proc") || path.starts_with("/sys");
        let read = files
            .read
            .iter()
            .filter(|path| !own(path) && path.is_file());
        let read = read.cloned();
        let read = read.chain(files.folders.iter().cloned());
        let write = files.write.iter().filter(|path| path.is_file()).cloned();
        let mut tries: Vec<(PathBuf, bool)> = read
            .chain(files.open.iter().map(by_number))
            .map(|path| (path, false))
            .chain(write.map(|path| (path, true)))
            .collect();
        let opens = |(path, write): &(PathBuf, bool)| {
            let mut options = File::options();
            options.read(!write).write(*write).open(path).is_ok()
        };
        // What doesn't open without the rules says nothing of them.
        tries.retain(opens);
        if tries.is_empty() {
            return true;
        }
        let tried =
            || sys::landlock_enforce(self.ruleset.as_fd()).is_ok() && tries.iter().all(opens);
        std::thread::scope(|scope| {
            let trial = std::thread::Builder::new().spawn_scoped(scope, tried);
            trial.is_ok_and(|t| t.join().unwrap_or(false))
        })
    }

    /// Puts the rules in force for good, and gives the interface's version if they hold: a folder
    /// they don't allow, the root, is tried.
    pub(super) fn enforce(self) -> Option<u32> {
        sys::landlock_enforce(self.ruleset.as_fd()).ok()?;
        let refused = File::open("/").is_err_and(|e| e.kind() == ErrorKind::PermissionDenied);
        refused.then_some(self.abi)
    }
}

/// The path that opens the file `file` is open on once more.
fn by_number(file: &File) -> PathBuf {
    format!("/proc/self/fd/{}", file.as_raw_fd()).into()
}

/// `path`, following links, as a handle that only names it.
fn named(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_refuses_what_it_knows() {
        let all = |abi| {
            let h = handled(abi);
            (h.files, h.network, h.scoped)
        };
        assert_eq!(all(1), (0x1FFF, 0, 0));
        assert_eq!(all(2), (0x3FFF, 0, 0));
        assert_eq!(all(3), (0x7FFF, 0, 0));
        assert_eq!(all(4), (0x7FFF, 0b11, 0));
        assert_eq!(all(5), (0xFFFF, 0b11, 0));
        assert_eq!(all(8), (0xFFFF, 0b11, 0b11));
        assert_eq!(all(9), (0x1_FFFF, 0b11, 0b11));
        // A version newer than this module: all it knows.
        assert_eq!(all(99), (0x1_FFFF, 0b1111, 0b11));
    }

    #[test]
    fn no_right_given_starts_a_program_or_makes_a_link() {
        for given in [READ, WRITE, MAKE, DEVICE, FINISH] {
            assert_eq!(given & (EXECUTE | REFER | RESOLVE_UNIX | 1 << 12), 0);
        }
    }
}
