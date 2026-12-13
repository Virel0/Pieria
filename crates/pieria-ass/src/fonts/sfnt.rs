//! Reading some tables of a font file in a folder rather than the whole file: its header, each
//! face's table directory, and the tables asked for, put together as a font of those tables
//! alone, which `skrifa` reads as it reads any font. The layout is OpenType's "font file"
//! chapter: a collection's header (`ttcf`, its count of faces and where each starts), each
//! face's offset table (its version and count of tables) and its table records (tag, checksum,
//! offset, length).
//!
//! A folder's files are read as they are found, so everything here is bounded: at most
//! [`MAX_FACES_PER_FILE`] faces of a collection and [`MAX_TABLES`] records of a face are read,
//! and no table is read until its length has been checked against what the caller allows.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{self, Read, Seek, SeekFrom};

/// The first four bytes of a collection.
const COLLECTION: [u8; 4] = *b"ttcf";
/// The first four bytes of one face: TrueType (version 1.0 and Apple's `true`) and OpenType
/// with CFF outlines.
const FACE_TAGS: [[u8; 4]; 3] = [[0, 1, 0, 0], *b"true", *b"OTTO"];

/// The most faces read from one collection.
pub(crate) const MAX_FACES_PER_FILE: u32 = 256;
/// The most table records read from one face; real fonts have a few dozen.
pub(crate) const MAX_TABLES: u16 = 256;

/// One table record of a face's directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) tag: [u8; 4],
    offset: u32,
    pub(crate) length: u32,
}

impl Record {
    /// Where the table lies in its file: its offset and length.
    pub(crate) fn location(&self) -> (u32, u32) {
        (self.offset, self.length)
    }
}

/// One face's directory: its version tag and table records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Directory {
    version: [u8; 4],
    pub(crate) records: Vec<Record>,
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn read_at<R: Read + Seek>(file: &mut R, at: u64, out: &mut [u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(out)
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..)
        .and_then(<[u8]>::first_chunk)
        .map_or(0, |b| u16::from_be_bytes(*b))
}

fn tag_at(bytes: &[u8], at: usize) -> [u8; 4] {
    bytes
        .get(at..)
        .and_then(<[u8]>::first_chunk)
        .copied()
        .unwrap_or_default()
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(tag_at(bytes, at))
}

/// Where each face of `file` starts: 0 for a font of one face, the offsets its header lists
/// for a collection (at most [`MAX_FACES_PER_FILE`]). Refused if it starts as neither does.
pub(crate) fn faces<R: Read + Seek>(file: &mut R) -> io::Result<Vec<u32>> {
    let mut header = [0u8; 12];
    read_at(file, 0, &mut header)?;
    let tag = tag_at(&header, 0);
    if FACE_TAGS.contains(&tag) {
        return Ok(vec![0]);
    }
    if tag != COLLECTION {
        return Err(invalid("not a font file"));
    }
    let count = u32_at(&header, 8).min(MAX_FACES_PER_FILE);
    let mut offsets = vec![0u8; count as usize * 4];
    read_at(file, 12, &mut offsets)?;
    Ok(offsets
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_be_bytes(*b))
        .collect())
}

/// The directory of the face starting at `offset`: at most [`MAX_TABLES`] records.
pub(crate) fn directory<R: Read + Seek>(file: &mut R, offset: u32) -> io::Result<Directory> {
    let mut head = [0u8; 12];
    read_at(file, u64::from(offset), &mut head)?;
    let version = tag_at(&head, 0);
    if !FACE_TAGS.contains(&version) {
        return Err(invalid("not a face"));
    }
    let count = u16_at(&head, 4).min(MAX_TABLES);
    let mut raw = vec![0u8; usize::from(count) * 16];
    read_at(file, u64::from(offset) + 12, &mut raw)?;
    let mut records: Vec<Record> = Vec::with_capacity(raw.len() / 16);
    for r in raw.as_chunks::<16>().0 {
        let record = Record {
            tag: tag_at(r, 0),
            offset: u32_at(r, 8),
            length: u32_at(r, 12),
        };
        // A tag listed twice is read once, as its first record says.
        if !records.iter().any(|k| k.tag == record.tag) {
            records.push(record);
        }
    }
    Ok(Directory { version, records })
}

/// A font of the tables of `face` for which `keep` gives a largest length, read from `file`:
/// a table longer than that, or running past the end of the file, is left out. The kept tables
/// together are taken from `budget`
/// before they're read, whether reading them then succeeds or not; if they would take more than
/// is left, nothing is read. The tables follow a directory sorted by tag, each at a multiple of
/// four bytes, as a font file lays them out.
pub(crate) fn subset<R: Read + Seek>(
    file: &mut R,
    face: &Directory,
    keep: impl Fn([u8; 4]) -> Option<u32>,
    budget: &mut u64,
) -> io::Result<Vec<u8>> {
    subset_sharing(file, face, keep, budget, &mut Shared::default())
}

/// The tables of one file read so far, by where they lie: the faces of a collection often
/// share tables (a CJK collection's weights share one large character map), which are then
/// read, and charged, once.
#[derive(Default)]
pub(crate) struct Shared {
    tables: HashMap<(u32, u32), Vec<u8>>,
}

/// As [`subset`], reading and charging only the tables `shared` doesn't hold yet, and keeping
/// those it reads there for the file's other faces.
pub(crate) fn subset_sharing<R: Read + Seek>(
    file: &mut R,
    face: &Directory,
    keep: impl Fn([u8; 4]) -> Option<u32>,
    budget: &mut u64,
    shared: &mut Shared,
) -> io::Result<Vec<u8>> {
    // A table running past the end of the file can't be read, so it's left out before anything
    // is charged for it.
    let size = file.seek(SeekFrom::End(0))?;
    let mut kept: Vec<Record> = face
        .records
        .iter()
        .filter(|r| keep(r.tag).is_some_and(|most| r.length <= most))
        .filter(|r| u64::from(r.offset) + u64::from(r.length) <= size)
        .copied()
        .collect();
    kept.sort_by_key(|r| r.tag);
    let bytes: u64 = kept.iter().map(|r| u64::from(r.length) + 3).sum();
    let new: u64 = kept
        .iter()
        .filter(|r| !shared.tables.contains_key(&r.location()))
        .map(|r| u64::from(r.length) + 3)
        .sum();
    if new > *budget {
        return Err(invalid("tables too large"));
    }
    *budget -= new;
    let count = kept.len() as u16;
    let start = 12 + 16 * usize::from(count);
    let mut out = Vec::with_capacity(start + bytes as usize);
    out.extend(face.version);
    out.extend(count.to_be_bytes());
    // OpenType's search fields: the largest power of two at most the count, times 16; its
    // log; and the rest.
    let power = if count == 0 {
        0
    } else {
        1u16 << (15 - count.leading_zeros())
    };
    let search = power.saturating_mul(16);
    out.extend(search.to_be_bytes());
    out.extend((power.max(1).trailing_zeros() as u16).to_be_bytes());
    out.extend((count.saturating_mul(16).saturating_sub(search)).to_be_bytes());
    let mut at = start;
    for record in &kept {
        out.extend(record.tag);
        out.extend(0u32.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend(record.length.to_be_bytes());
        at += (record.length as usize).next_multiple_of(4);
    }
    for record in &kept {
        let table = match shared.tables.entry(record.location()) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(room) => {
                let mut table = vec![0u8; record.length as usize];
                read_at(file, u64::from(record.offset), &mut table)?;
                room.insert(table)
            }
        };
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
