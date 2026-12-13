//! Finding the files in font folders, bounded and inside each folder: at most
//! [`Bounds::entries`] directory entries are looked at under each folder searched (past them,
//! that folder's walk ends and the next folder's starts) and [`Bounds::files`] files kept, folders
//! are entered at most [`Bounds::depth`] deep, and links are never followed out of the folder.
//! A link to a file is taken only where the file it names lies inside the folder searched; a
//! link to a folder is never entered, so a link loop can't make the walk go round. Within each
//! folder entries are taken in name order, so the same folders give the same files.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// How much of the folders the walk and the reading after it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// How many folders deep the walk goes below each folder searched.
    pub(crate) depth: usize,
    /// The most directory entries looked at under each folder searched.
    pub(crate) entries: usize,
    /// The most files kept.
    pub(crate) files: usize,
    /// The most faces indexed.
    pub(crate) faces: usize,
    /// The most bytes read to index the files (their headers, directories and the tables
    /// indexing reads), and the most of that one file may take.
    pub(crate) scan_bytes: u64,
    pub(crate) file_bytes: u64,
    /// The most bytes one face loaded from a file may take.
    pub(crate) face_bytes: u64,
    /// The most bytes all faces loaded from files may take together, and how many there may
    /// be.
    pub(crate) loaded_bytes: u64,
    pub(crate) loaded: usize,
}

impl Default for Bounds {
    /// Enough for a desktop system's fonts, several times over (a few hundred files and under
    /// a thousand faces, whose naming and character tables take under 20 MB, the largest file
    /// about 2 MB of them), and for its largest outline fonts (the faces of a CJK collection
    /// take tens of megabytes). The files and faces kept are cut in name order, so they are
    /// set high enough that a Linux system with every Noto family (some thousands of files,
    /// where `noto` sorts before `noto-cjk`) is indexed whole: the reading budget, which the
    /// index's own entries are charged against, is what bounds it.
    fn default() -> Self {
        Self {
            depth: 16,
            entries: 65_536,
            files: 16_384,
            faces: 16_384,
            scan_bytes: 256 << 20,
            file_bytes: 16 << 20,
            face_bytes: 64 << 20,
            loaded_bytes: 256 << 20,
            loaded: 64,
        }
    }
}

/// The files under `roots`, in the order the roots are given, at most `bounds.files`. Each
/// root has its own allowance of entries, so one past it ends only its own walk.
pub(crate) fn files(roots: &[PathBuf], bounds: &Bounds) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        // A folder that doesn't exist, or can't be read, has no fonts.
        let Ok(root) = fs::canonicalize(root) else {
            continue;
        };
        let mut entries = 0usize;
        let mut folders = vec![(root.clone(), 0usize)];
        while let Some((folder, depth)) = folders.pop() {
            let Some(names) = listing(&folder, &mut entries, bounds.entries) else {
                break;
            };
            let mut below = Vec::new();
            for entry in names {
                let file = match entry.file_type() {
                    Ok(kind) if kind.is_dir() => {
                        if depth < bounds.depth {
                            below.push((entry.path(), depth + 1));
                        }
                        None
                    }
                    Ok(kind) if kind.is_file() => Some(entry.path()),
                    Ok(kind) if kind.is_symlink() => linked_file(&entry.path(), &root),
                    _ => None,
                };
                if let Some(file) = file.filter(|f| seen.insert(f.clone())) {
                    found.push(file);
                    if found.len() >= bounds.files {
                        return found;
                    }
                }
            }
            // Taken from the end, so put in reverse to walk folders in name order.
            folders.extend(below.into_iter().rev());
        }
    }
    found
}

/// The entries of `folder` in name order, counted into `entries`; None once that passes
/// `most`. A folder that can't be read has none.
fn listing(folder: &Path, entries: &mut usize, most: usize) -> Option<Vec<fs::DirEntry>> {
    let Ok(listing) = fs::read_dir(folder) else {
        return Some(Vec::new());
    };
    let mut names = Vec::new();
    for entry in listing.flatten() {
        *entries += 1;
        if *entries > most {
            return None;
        }
        names.push(entry);
    }
    names.sort_by_key(fs::DirEntry::file_name);
    Some(names)
}

/// The file the link at `link` names, if it is a regular file inside `root`.
fn linked_file(link: &Path, root: &Path) -> Option<PathBuf> {
    let target = fs::canonicalize(link).ok()?;
    let inside = target.starts_with(root);
    (inside && fs::metadata(&target).ok()?.is_file()).then_some(target)
}

/// `O_NONBLOCK`, which std doesn't name: opening a FIFO with it doesn't wait for a writer.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) const NONBLOCK: i32 = 0o4000;
/// `O_NONBLOCK` on Apple's systems and FreeBSD.
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "tvos",
    target_os = "freebsd"
))]
pub(crate) const NONBLOCK: i32 = 0x4;

/// The file at `path` opened for reading, if it is a regular file. Its type was checked when
/// its folder was listed, but the file may have been replaced since, by a FIFO for one, which
/// a plain open would wait on for a writer: it's opened without waiting (`O_NONBLOCK`, which
/// changes nothing for a regular file's reads) and its type checked again on the open handle.
/// On a Unix-like system whose `O_NONBLOCK` isn't known here, nothing is opened.
pub(crate) fn open(path: &Path) -> Option<fs::File> {
    let file = open_without_waiting(path)?;
    file.metadata().ok()?.is_file().then_some(file)
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "tvos",
    target_os = "freebsd"
))]
fn open_without_waiting(path: &Path) -> Option<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCK)
        .open(path)
        .ok()
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "freebsd"
    ))
))]
fn open_without_waiting(_: &Path) -> Option<fs::File> {
    None
}

/// Elsewhere there are no FIFOs in folders to wait on.
#[cfg(not(unix))]
fn open_without_waiting(path: &Path) -> Option<fs::File> {
    fs::File::open(path).ok()
}
