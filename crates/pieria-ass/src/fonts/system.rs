//! Fonts in folders, searched only when a script needs them: a family no attached or given
//! font has, or a character none of them has. The first time, the folders' files are walked
//! ([`walk`]) and each face indexed from its naming, weight and character tables alone
//! ([`sfnt`]): its names, weight and slant, and the characters it maps. A face is loaded, its
//! own tables only, when a family or character picks it, and each at most once.
//!
//! Indexing reads at most [`Bounds::scan_bytes`], with each table it reads capped
//! ([`INDEX_TABLES`]); a face's character map is read for at most [`MAX_MAPPINGS`] characters
//! and kept as at most [`MAX_RANGES`] ranges (past either, the face is taken to have every
//! character after the last, and checked when loaded). At most [`Bounds::loaded`] faces of
//! [`Bounds::face_bytes`] each are loaded, within [`Bounds::loaded_bytes`] in all.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use skrifa::font::Font;
use skrifa::font::attribute::Style;

use super::walk::{self, Bounds};
use super::{Data, Face, Tier, guard, names, sfnt};

/// The tables indexing reads, and the longest of each it reads: a longer one is left out.
const INDEX_TABLES: [([u8; 4], u32); 5] = [
    (*b"OS/2", 4 << 10),
    (*b"cmap", 4 << 20),
    (*b"head", 4 << 10),
    (*b"maxp", 4 << 10),
    (*b"name", 1 << 20),
];
/// The most characters of one face's map read; a CJK font maps about 45,000.
pub(crate) const MAX_MAPPINGS: usize = 1 << 17;
/// The most ranges of characters kept for one face.
pub(crate) const MAX_RANGES: usize = 1 << 14;
/// The most faces tried for one character: a face whose ranges were cut short may lack it.
const TRIED_PER_CHARACTER: usize = 4;
/// The most families looked up and not found that are remembered.
const MISSES: usize = 4096;

/// The characters a face maps, as ranges from the first to the last, in order.
type Ranges = Arc<Vec<(u32, u32)>>;

/// One face of a file in the folders.
struct Entry {
    path: PathBuf,
    /// Where the face starts in its file.
    offset: u32,
    /// Its family, full and PostScript names, lower case.
    names: Vec<String>,
    weight: f32,
    italic: bool,
    /// The characters it maps, as ranges from the first to the last, in order; shared by the
    /// faces of a file that share a character map.
    ranges: Ranges,
}

/// The folders, their index once made, and what was loaded from them.
pub(crate) struct Folders {
    roots: Vec<PathBuf>,
    bounds: Bounds,
    index: Option<Vec<Entry>>,
    /// Bytes read to make the index.
    scanned: u64,
    /// Entries tried (loaded, or found unreadable), never tried again.
    tried: HashSet<usize>,
    loaded_bytes: u64,
    /// Families looked up and not found, with the weight and slant asked for.
    missed: HashSet<(String, u16, bool)>,
}

impl Folders {
    /// The folders `roots`, searched within `bounds`; nothing is read until they are searched.
    pub(crate) fn new(roots: Vec<PathBuf>, bounds: Bounds) -> Self {
        Self {
            roots,
            bounds,
            index: None,
            scanned: 0,
            tried: HashSet::new(),
            loaded_bytes: 0,
            missed: HashSet::new(),
        }
    }

    /// The index, made the first time it's asked for.
    fn index(&mut self) -> &[Entry] {
        let (roots, bounds, scanned) = (&self.roots, &self.bounds, &mut self.scanned);
        self.index.get_or_insert_with(|| {
            let (entries, read) = index(roots, bounds);
            *scanned = read;
            entries
        })
    }

    /// How many faces the folders' index holds, making it if need be.
    #[cfg(test)]
    pub(crate) fn indexed(&mut self) -> usize {
        self.index().len()
    }

    /// The face of `family` (lower case) nearest `weight` and `italic`, loaded, unless one was
    /// loaded before or none is found.
    pub(crate) fn family(&mut self, family: &str, weight: u16, italic: bool) -> Option<Face> {
        let key = (family.to_owned(), weight, italic);
        if self.missed.contains(&key) {
            return None;
        }
        let entries = self.index();
        let named = (0..entries.len()).filter(|&i| {
            entries
                .get(i)
                .is_some_and(|e| e.names.iter().any(|n| n == family))
        });
        let found = closest(entries, named, weight, italic);
        let Some(entry) = found else {
            if self.missed.len() >= MISSES {
                self.missed.clear();
            }
            self.missed.insert(key);
            return None;
        };
        self.load(entry)
    }

    /// Faces not yet loaded that map `c`, the nearest `weight` and `italic` first, loaded in
    /// turn until one has it: at most [`TRIED_PER_CHARACTER`].
    pub(crate) fn character(&mut self, c: char, weight: u16, italic: bool) -> Vec<Face> {
        let code = u32::from(c);
        let entries = self.index();
        let mut maps: Vec<usize> = (0..entries.len())
            .filter(|&i| entries.get(i).is_some_and(|e| maps_code(&e.ranges, code)))
            .collect();
        maps.retain(|i| !self.tried.contains(i));
        let entries = self.index();
        maps.sort_by_key(|&i| {
            entries
                .get(i)
                .map_or(u32::MAX, |e| distance(e, weight, italic))
        });
        let mut loaded = Vec::new();
        for entry in maps.into_iter().take(TRIED_PER_CHARACTER) {
            if let Some(face) = self.load(entry) {
                let has = face.maps(c);
                loaded.push(face);
                if has {
                    break;
                }
            }
        }
        loaded
    }

    /// Entry `entry`'s face, its tables read from its file, unless it was tried before or the
    /// loaded faces' bounds are reached.
    fn load(&mut self, entry: usize) -> Option<Face> {
        if !self.tried.insert(entry) || self.tried.len() > self.bounds.loaded {
            return None;
        }
        let mut room = self
            .bounds
            .face_bytes
            .min(self.bounds.loaded_bytes.saturating_sub(self.loaded_bytes));
        let (path, offset) = self
            .index()
            .get(entry)
            .map(|e| (e.path.clone(), e.offset))?;
        let mut file = walk::open(&path)?;
        let directory = sfnt::directory(&mut file, offset).ok()?;
        let data = sfnt::subset(&mut file, &directory, |_| Some(u32::MAX), &mut room).ok()?;
        self.loaded_bytes = self.loaded_bytes.saturating_add(data.len() as u64);
        let data: Data = Arc::new(data);
        Face::load(&data, 0, Tier::System)
    }
}

impl Entry {
    /// About how many bytes it holds: its path, names and ranges, and a little for itself.
    fn size(&self) -> u64 {
        let names: usize = self.names.iter().map(String::len).sum();
        let held = self.path.as_os_str().len() + names + 8 * self.ranges.len();
        held as u64 + 128
    }
}

/// Whether `ranges`, in order, hold `code`.
fn maps_code(ranges: &[(u32, u32)], code: u32) -> bool {
    let at = ranges.partition_point(|&(_, last)| last < code);
    ranges.get(at).is_some_and(|&(first, _)| first <= code)
}

/// How far a face is from `weight` and `italic`: a slant that differs counts as much as 1,000
/// of weight, as for loaded faces.
fn distance(entry: &Entry, weight: u16, italic: bool) -> u32 {
    let slant = if entry.italic == italic { 0 } else { 1000 };
    slant + (entry.weight - f32::from(weight)).abs() as u32
}

/// Of `among`, the entry nearest `weight` and `italic`.
fn closest(
    entries: &[Entry],
    among: impl Iterator<Item = usize>,
    weight: u16,
    italic: bool,
) -> Option<usize> {
    among.min_by_key(|&i| {
        entries
            .get(i)
            .map_or(u32::MAX, |e| distance(e, weight, italic))
    })
}

/// Every face of the files in `roots`, within `bounds`, and the bytes read to find them.
fn index(roots: &[PathBuf], bounds: &Bounds) -> (Vec<Entry>, u64) {
    let mut entries = Vec::new();
    let mut budget = bounds.scan_bytes;
    for path in walk::files(roots, bounds) {
        if entries.len() >= bounds.faces || budget == 0 {
            break;
        }
        // Each file reads within a share of what's left, so one can't use it all up.
        let share = budget.min(bounds.file_bytes);
        let mut left = share;
        index_file(&path, &mut left, bounds.faces, &mut entries);
        budget -= share - left;
    }
    (entries, bounds.scan_bytes - budget)
}

/// Adds the faces of the file at `path` to `entries`, at most `faces` in all, reading within
/// `budget`.
fn index_file(path: &Path, budget: &mut u64, faces: usize, entries: &mut Vec<Entry>) {
    let Some(mut file) = walk::open(path) else {
        return;
    };
    *budget = budget.saturating_sub(12);
    let Ok(offsets) = sfnt::faces(&mut file) else {
        return;
    };
    *budget = budget.saturating_sub(4 * offsets.len() as u64);
    // Tables and character ranges the file's faces share, read and charged once.
    let mut shared = sfnt::Shared::default();
    let mut maps: HashMap<(u32, u32), Ranges> = HashMap::new();
    for offset in offsets {
        if entries.len() >= faces || *budget == 0 {
            return;
        }
        // A directory read takes its header, and its records if it has them.
        *budget = budget.saturating_sub(12);
        let Ok(directory) = sfnt::directory(&mut file, offset) else {
            continue;
        };
        *budget = budget.saturating_sub(16 * directory.records.len() as u64);
        let wanted = |tag| {
            INDEX_TABLES
                .iter()
                .find(|(t, _)| *t == tag)
                .map(|(_, n)| *n)
        };
        let Ok(tables) = sfnt::subset_sharing(&mut file, &directory, wanted, budget, &mut shared)
        else {
            continue;
        };
        let cmap = directory
            .records
            .iter()
            .find(|r| r.tag == *b"cmap")
            .map(sfnt::Record::location);
        let known = cmap.and_then(|at| maps.get(&at)).cloned();
        let reused = known.is_some();
        if let Some(entry) = describe(tables, path, offset, known) {
            // What the index keeps comes out of the same budget as what it reads; ranges shared
            // with an earlier face were charged with it.
            let ranges = if reused { 8 * entry.ranges.len() } else { 0 };
            *budget = budget.saturating_sub(entry.size() - ranges as u64);
            if let Some(at) = cmap {
                maps.entry(at).or_insert_with(|| entry.ranges.clone());
            }
            entries.push(entry);
        }
    }
}

/// The entry for a face of `tables` (its naming, weight and character tables) at `offset` in
/// the file at `path`, with `ranges` if another face's character map, the same as its own,
/// already gave them; None if `skrifa` can't read them or panics.
fn describe(
    tables: Vec<u8>,
    path: &std::path::Path,
    offset: u32,
    ranges: Option<Ranges>,
) -> Option<Entry> {
    let data: Data = Arc::new(tables);
    guard(|| {
        let font = Font::new(data, 0)?;
        let attributes = font.default_attributes();
        Some(Entry {
            path: path.to_path_buf(),
            offset,
            names: names(&font),
            weight: attributes.weight.value(),
            italic: !matches!(attributes.style, Style::Normal),
            ranges: ranges.unwrap_or_else(|| Arc::new(self::ranges(&font))),
        })
    })
    .flatten()
}

/// The characters `font` maps, as ranges in order: at most [`MAX_MAPPINGS`] characters read
/// and [`MAX_RANGES`] ranges kept. Past either, the last range runs to the last character
/// there is, so the face is tried, and checked, for any character after it.
fn ranges(font: &Font) -> Vec<(u32, u32)> {
    let mut codes: Vec<u32> = Vec::new();
    let mut cut = false;
    for (n, (code, _)) in font.charmap().unicodes().enumerate() {
        if n >= MAX_MAPPINGS {
            cut = true;
            break;
        }
        codes.push(code);
    }
    codes.sort_unstable();
    codes.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for code in codes {
        if let Some((_, last)) = ranges.last_mut()
            && *last + 1 == code
        {
            *last = code;
        } else if ranges.len() < MAX_RANGES {
            ranges.push((code, code));
        } else {
            cut = true;
            break;
        }
    }
    if cut && let Some((_, last)) = ranges.last_mut() {
        *last = u32::from(char::MAX);
    }
    ranges
}

#[cfg(test)]
impl Folders {
    /// Whether the folders were searched, and how many bytes that read.
    pub(crate) fn searched(&self) -> Option<u64> {
        self.index.as_ref().map(|_| self.scanned)
    }

    /// The bytes the index keeps, as charged against its budget.
    pub(crate) fn kept(&mut self) -> u64 {
        self.index().iter().map(Entry::size).sum()
    }

    /// Each indexed face's file and names.
    pub(crate) fn names(&mut self) -> Vec<(PathBuf, Vec<String>)> {
        self.index()
            .iter()
            .map(|e| (e.path.clone(), e.names.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests;
