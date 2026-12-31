//! Locking the process in before it reads a file (`docs/decisions/locked-in.md`): [`enter`] works
//! out from the arguments which files the command needs ([`access`]), opens its inputs, makes its
//! outputs, and takes the lock (`pieria-lock`), all before a byte is read or a thread started. A
//! command that asked for a file `access` doesn't know it needs is refused it.
//!
//! The commands open and finish their files through this module. Until [`enter`] has locked the
//! files, as in tests and on systems without the lock, each of these does just what `std::fs`
//! does.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use pieria_lock::{Act, Files, Helper, Lock};
use serde::Serialize;

use crate::Failure;

mod access;
mod drivers;

use access::{Access, Output};

/// The exit status where `--require-lock` was given and part of the lock isn't on: one of its own,
/// so that a host doesn't take the file for one to give to another tool.
const NOT_LOCKED: u8 = 6;

/// The most inputs opened before the lock: past them (an album of many files), each is opened by
/// its name when its turn comes, as a process may only have so many open.
const MOST_OPEN: usize = 64;

/// The parts of the lock that are on, once it's taken.
static LOCK: OnceLock<Lock> = OnceLock::new();

/// What was opened and made before the files were locked; none until they are.
static HELD: Mutex<Option<Held>> = Mutex::new(None);

#[derive(Default)]
struct Held {
    inputs: Vec<Input>,
    /// The files and folders made for the job, which hasn't asked for them yet.
    made: Vec<Act>,
    /// The outputs that couldn't be made, and why, which the job is told when it tries.
    failed: Vec<(PathBuf, io::Error)>,
    helper: Option<Helper>,
}

struct Input {
    name: OsString,
    /// The file, until the job first asks for it.
    first: Option<File>,
    /// The same, to open it again from, whatever its name has come to mean.
    again: File,
}

fn held() -> MutexGuard<'static, Option<Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens what the command `args` ask for needs, and locks the process in. With `required`, status
/// 6 unless every part of the lock is on.
pub(crate) fn enter(args: &[OsString], required: bool) -> Result<(), Failure> {
    let access = access::of(args);
    let mut files = Files::default();
    if pieria_lock::files_can_be_locked() {
        *held() = Some(Held::prepare(&access, &mut files));
        if access.gpu {
            pieria_lock::keep_no_driver_caches();
            drivers::allow(&mut files);
        }
    }
    let lock = pieria_lock::enter(&files);
    let _ = LOCK.set(lock);
    if required && !lock.full() {
        return Err(Failure::new(
            NOT_LOCKED,
            "--require-lock: part of the lock isn't on here (`pieria lock` says which)",
        ));
    }
    Ok(())
}

/// Removes what was made for a job that ended without asking for it, and ends the process that
/// finishes files.
pub(crate) fn leave() {
    let Some(mut held) = held().take() else {
        return;
    };
    for act in std::mem::take(&mut held.made).iter().rev() {
        held.remove_unused(act);
    }
}

/// What `pieria lock` prints.
#[derive(Serialize)]
pub(crate) struct Report {
    /// Whether every part is on, so that `--require-lock` runs a command.
    full: bool,
    /// `full`, `partial` (files can't be opened, but can be emptied) or `none`.
    files: &'static str,
    /// The version of Landlock's interface, where files are locked with it.
    landlock: Option<u32>,
    network: bool,
    programs: bool,
    no_new_privileges: bool,
}

/// Which parts of the lock are on.
pub(crate) fn report() -> Report {
    let lock = LOCK.get().copied().unwrap_or_default();
    Report {
        full: lock.full(),
        files: match lock.landlock {
            None => "none",
            Some(_) if lock.files_in_part() => "partial",
            Some(_) => "full",
        },
        landlock: lock.landlock,
        network: lock.calls,
        programs: lock.calls,
        no_new_privileges: lock.no_new_privileges,
    }
}

impl Held {
    /// Opens the inputs and makes the outputs `access` names, and adds to `files` what the job may
    /// still open by name.
    fn prepare(access: &Access, files: &mut Files) -> Self {
        let mut held = Self::default();
        files.read.extend(access.read.iter().cloned());
        if access.inputs.len() > MOST_OPEN {
            files.read.extend(access.inputs.iter().map(PathBuf::from));
        } else {
            for name in &access.inputs {
                let opened = File::open(name).and_then(|f| Ok((f.try_clone()?, f.try_clone()?, f)));
                // The job is told why when it opens it itself, before it makes any output.
                let Ok((rule, again, first)) = opened else {
                    return held;
                };
                if !access.once {
                    files.open.push(rule);
                }
                held.inputs.push(Input {
                    name: name.clone(),
                    first: Some(first),
                    again,
                });
            }
        }
        let acts = held.make(&access.output, files);
        if !acts.is_empty() {
            // Without it, the job can't rename or remove its output, and says so.
            held.helper = Helper::start(acts).ok();
        }
        held
    }

    /// Makes the files or folder of `output`, adds them to `files`, and gives what the job may
    /// need done with them that it can't do itself.
    fn make(&mut self, output: &Output, files: &mut Files) -> Vec<Act> {
        match output {
            Output::None => Vec::new(),
            Output::File(path) => {
                self.make_file(path);
                files.write.push(path.clone());
                // A device or a pipe is never removed.
                match std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
                    true => vec![Act::Remove(path.clone())],
                    false => Vec::new(),
                }
            }
            Output::Renamed(path, parts) => {
                let mut acts = Vec::new();
                for part in parts {
                    self.make_file(part);
                    files.write.push(part.clone());
                    acts.push(Act::Remove(part.clone()));
                    acts.push(Act::Rename(part.clone(), path.clone()));
                }
                acts
            }
            Output::Copy(path) => {
                let mut parts = crate::remux::matroska::part_names(path);
                let free = parts.find(|part| !self.is_taken(part));
                free.map_or(Vec::new(), |part| {
                    files.write.push(part.clone());
                    vec![Act::Remove(part.clone()), Act::Rename(part, path.clone())]
                })
            }
            Output::Folder(path) => {
                files.folders.push(path.clone());
                Vec::new()
            }
            Output::MadeFolder(path) => {
                self.make_folders(path);
                files.folders.push(path.clone());
                self.made.clone()
            }
            Output::PrivateFolder(path) => {
                match private_folder(path) {
                    // Its host removes the folder it's in, whatever became of the job.
                    Ok(()) => self.made.push(Act::RemoveFolder(path.clone())),
                    Err(e) => self.failed.push((path.clone(), e)),
                }
                files.folders.push(path.clone());
                Vec::new()
            }
        }
    }

    /// Makes an empty file at `path` unless something is there.
    fn make_file(&mut self, path: &Path) {
        let mut options = File::options();
        options.write(true).create_new(true);
        match options.open(path) {
            Ok(_) => self.made.push(Act::Remove(path.to_owned())),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // A link to a file that isn't there yet: made where it leads, as the job would.
                if matches!(path.try_exists(), Ok(false)) {
                    let _ = File::options().append(true).create(true).open(path);
                }
            }
            Err(e) => self.failed.push((path.to_owned(), e)),
        }
    }

    /// Whether `path` is there already; made if not, or found impossible to make, which ends the
    /// search for a free name.
    fn is_taken(&mut self, path: &Path) -> bool {
        let before = self.made.len() + self.failed.len();
        self.make_file(path);
        self.made.len() + self.failed.len() == before
    }

    /// Makes the folder `path` and those above it that aren't there.
    fn make_folders(&mut self, path: &Path) {
        let missing: Vec<&Path> = path
            .ancestors()
            .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
            .collect();
        for folder in missing.into_iter().rev() {
            match std::fs::create_dir(folder) {
                Ok(()) => self.made.push(Act::RemoveFolder(folder.to_owned())),
                Err(e) => return self.failed.push((path.to_owned(), e)),
            }
        }
    }

    /// Notes that the job uses `path`: whether it was made for it.
    fn claim(&mut self, path: &Path) -> bool {
        let before = self.made.len();
        self.made.retain(|act| match act {
            Act::Remove(made) | Act::RemoveFolder(made) | Act::Rename(made, _) => made != path,
        });
        self.made.len() != before
    }

    /// Why `path` couldn't be made, if it couldn't.
    fn failure(&mut self, path: &Path) -> Option<io::Error> {
        let at = self.failed.iter().position(|(p, _)| p == path)?;
        Some(self.failed.swap_remove(at).1)
    }

    /// Removes a file or folder made for the job, which it never used: one still empty.
    fn remove_unused(&mut self, act: &Act) {
        let empty = match act {
            Act::Remove(path) => std::fs::metadata(path).is_ok_and(|m| m.len() == 0),
            // A folder is only removed if it's empty.
            Act::RemoveFolder(_) => true,
            Act::Rename(..) => false,
        };
        if let Some(helper) = self.helper.as_mut().filter(|_| empty) {
            // Nothing more can be done for one that can't be removed.
            let _ = helper.act(act);
        }
    }
}

/// Makes a folder at `path` only this user can open.
fn private_folder(path: &Path) -> io::Result<()> {
    let mut dir = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    dir.create(path)
}

/// Opens an input to read, from its start: the file opened before the lock, whatever its name has
/// come to mean since.
pub(crate) fn open(name: &OsString) -> io::Result<File> {
    let mut held = held();
    let input = held
        .as_mut()
        .and_then(|h| h.inputs.iter_mut().find(|i| i.name == *name));
    let Some(input) = input else {
        return File::open(name);
    };
    if let Some(first) = input.first.take() {
        return Ok(first);
    }
    open_again(&input.again).or_else(|_| File::open(name))
}

/// Opens the file `file` is open on once more, with a place in it of its own.
#[cfg(target_os = "linux")]
fn open_again(file: &File) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// Files are held only where they can be locked.
#[cfg(not(target_os = "linux"))]
fn open_again(_: &File) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `File::create` for an output.
pub(crate) fn create(path: impl AsRef<Path>) -> io::Result<File> {
    open_output(
        path.as_ref(),
        File::options().write(true).create(true).truncate(true),
    )
}

/// Opens the output `path` with `options`, which may make it.
pub(crate) fn open_output(path: &Path, options: &OpenOptions) -> io::Result<File> {
    if let Some(held) = held().as_mut() {
        if let Some(why) = held.failure(path) {
            return Err(why);
        }
        held.claim(path);
    }
    options.open(path)
}

/// Opens the output `path` with `options` as a new file, or fails if something is there already
/// that wasn't made for this job.
pub(crate) fn create_new(path: &Path, options: &OpenOptions) -> io::Result<File> {
    if let Some(held) = held().as_mut() {
        if let Some(why) = held.failure(path) {
            return Err(why);
        }
        if held.claim(path) {
            return options.open(path);
        }
    }
    options.clone().create_new(true).open(path)
}

/// `std::fs::create_dir_all` for the folder a job writes in.
pub(crate) fn create_dir_all(path: &Path) -> io::Result<()> {
    if let Some(held) = held().as_mut() {
        if let Some(why) = held.failure(path) {
            return Err(why);
        }
        // Those above it stay too. What they needed a helper for is past.
        for folder in path.ancestors() {
            held.claim(folder);
        }
        held.helper = None;
    }
    std::fs::create_dir_all(path)
}

/// Makes a new folder at `path` only this user can open, or fails if something is there already
/// that wasn't made for this job.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    if let Some(held) = held().as_mut() {
        if let Some(why) = held.failure(path) {
            return Err(why);
        }
        if held.claim(path) {
            return Ok(());
        }
    }
    private_folder(path)
}

/// `std::fs::remove_file` for an output.
pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
    done_by_helper(&Act::Remove(path.to_owned())).unwrap_or_else(|| std::fs::remove_file(path))
}

/// `std::fs::rename` for an output, put in place once whole.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    done_by_helper(&Act::Rename(from.to_owned(), to.to_owned()))
        .unwrap_or_else(|| std::fs::rename(from, to))
}

/// What the helper made of `act`, if there is one and it was given it.
fn done_by_helper(act: &Act) -> Option<io::Result<()>> {
    held().as_mut()?.helper.as_mut()?.act(act)
}

/// `Threads::free`, measured once: arguments are read before the lock and again by the command.
pub(crate) fn free_threads() -> pieria_core::Threads {
    static FREE: OnceLock<pieria_core::Threads> = OnceLock::new();
    *FREE.get_or_init(pieria_core::Threads::free)
}
