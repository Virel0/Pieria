//! OpenDML's indexes (the OpenDML AVI File Format Extensions 1.02, "Proposed Index List"): a
//! stream's `indx` chunk in its stream list, either a super index whose entries point at
//! standard index chunks (`ix##`) wherever the file holds them, or a standard index itself.
//! A standard index gives each data chunk's place as an offset from its base, pointing at the
//! data rather than the chunk's header, and its size, whose top bit is set for a chunk that
//! isn't a keyframe. A field index adds where a frame's second field starts, which isn't read.

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::Entry;
use crate::fields::Fields;
use crate::riff::header;

/// `bIndexType`: the entries point at index chunks, or at data chunks.
const INDEX_OF_INDEXES: u8 = 0x00;
const INDEX_OF_CHUNKS: u8 = 0x01;

/// The top bit of a standard index entry's size: the chunk isn't a keyframe.
const NOT_KEYFRAME: u32 = 1 << 31;

/// The bytes of a base index's header after the chunk header, up to its entries: 12 for its
/// common fields and 12 more for a super index's reserved words or a standard index's base and
/// reserved word.
const HEADER_LEN: usize = 24;

/// A stream's `indx` chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Indx {
    /// A super index: where each standard index chunk is.
    Super(Vec<SuperEntry>),
    /// A standard index, the stream's only one.
    Chunks(Vec<Entry>),
}

/// One entry of a super index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SuperEntry {
    /// Where the standard index chunk's header is, from the file's start.
    pub offset: u64,
    /// The chunk's size.
    pub size: u32,
}

/// What a base index's header says.
struct Base {
    longs_per_entry: u16,
    kind: u8,
    entries: u32,
    /// A standard index's base offset; nothing for a super index.
    base: u64,
}

fn base(f: &mut Fields<'_>) -> Result<Base, Error> {
    let longs_per_entry = f.u16()?;
    let _sub_type = f.array::<1>()?;
    let [kind] = f.array()?;
    let entries = f.u32()?;
    let _chunk_id = f.array::<4>()?;
    let base = f.u64()?;
    let _reserved = f.u32()?;
    Ok(Base {
        longs_per_entry,
        kind,
        entries,
        base: if kind == INDEX_OF_CHUNKS { base } else { 0 },
    })
}

/// Reads an `indx` chunk's data, which starts at byte `at`.
pub(crate) fn parse_indx(data: &[u8], at: u64, limits: &Limits) -> Result<Indx, Error> {
    let mut f = Fields::new(data, at);
    let b = base(&mut f)?;
    let count = limits.elements(u64::from(b.entries), at)?;
    match b.kind {
        INDEX_OF_INDEXES => {
            if b.longs_per_entry != 4 {
                return Err(invalid(at, "a super index entry that isn't four words"));
            }
            let mut entries = Vec::with_capacity(count.min(data.len() / 16));
            for _ in 0..count {
                let offset = f.u64()?;
                let size = f.u32()?;
                let _duration = f.u32()?;
                // Writers reserve room for more entries than they use, left zero.
                if offset != 0 {
                    entries.push(SuperEntry { offset, size });
                }
            }
            Ok(Indx::Super(entries))
        }
        INDEX_OF_CHUNKS => {
            let longs = usize::from(b.longs_per_entry);
            if longs < 2 {
                return Err(invalid(at, "a standard index entry shorter than two words"));
            }
            let mut entries = Vec::with_capacity(count.min(data.len() / 8));
            for _ in 0..count {
                let mut e = Fields::new(f.take(longs * 4)?, f.position());
                entries.push(entry(b.base, e.u32()?, e.u32()?));
            }
            Ok(Indx::Chunks(entries))
        }
        _ => Err(Error::Unsupported {
            at,
            what: "an OpenDML index of a kind other than indexes or chunks",
        }),
    }
}

fn entry(base: u64, offset: u32, size: u32) -> Entry {
    Entry {
        offset: base.saturating_add(u64::from(offset)),
        size: size & !NOT_KEYFRAME,
        keyframe: Some(size & NOT_KEYFRAME == 0),
    }
}

/// The entries of the standard index chunk whose header is at `at`, added to `out`, with
/// `before` entries already held for other streams, all within `limits`.
pub(crate) fn read_standard<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    at: u64,
    out: &mut Vec<Entry>,
    before: u64,
    limits: &Limits,
) -> Result<(), Error> {
    let h = header(source, at)?;
    let mut head = [0u8; HEADER_LEN];
    read_exact_at(source, h.data_at(), &mut head)?;
    let b = base(&mut Fields::new(&head, h.data_at()))?;
    if b.kind != INDEX_OF_CHUNKS || b.longs_per_entry < 2 {
        return Err(invalid(
            at,
            "a super index pointing at something not a standard index",
        ));
    }
    let stride = u64::from(b.longs_per_entry) * 4;
    let room = u64::from(h.size).saturating_sub(HEADER_LEN as u64) / stride;
    if u64::from(b.entries) > room {
        return Err(invalid(
            at,
            "a standard index with more entries than its chunk holds",
        ));
    }
    let total = (out.len() as u64)
        .saturating_add(before)
        .saturating_add(u64::from(b.entries));
    limits.elements(total, at)?;
    let mut pair = [0u8; 8];
    let first = h.data_at().saturating_add(HEADER_LEN as u64);
    for i in 0..u64::from(b.entries) {
        read_exact_at(source, first.saturating_add(i * stride), &mut pair)?;
        let [o0, o1, o2, o3, s0, s1, s2, s3] = pair;
        out.push(entry(
            b.base,
            u32::from_le_bytes([o0, o1, o2, o3]),
            u32::from_le_bytes([s0, s1, s2, s3]),
        ));
    }
    Ok(())
}

fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

#[cfg(test)]
mod tests;
