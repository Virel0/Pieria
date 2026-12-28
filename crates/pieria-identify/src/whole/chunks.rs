//! RIFF's and AIFF's chunks, by their headers: an ID, a size, and data padded to an even length.

use pieria_core::{Buffered, Error, Limits, Source};

use super::framed::after;
use super::listed::gaps;
use crate::part::read;
use crate::report::Place;
use crate::signature::{be32, le32};
use crate::stray::Stray;

/// Chunks that are padding.
const PADDING: &[&[u8; 4]] = &[
    b"JUNK", b"junk", b"JUNQ", b"PAD ", b"FLLR", b"filr", b"FILL",
];

/// Chunks known in WAV, AIFF and AVI files, by their formats' documents and common writers.
#[rustfmt::skip]
const KNOWN: &[&[u8; 4]] = &[
    b"fmt ", b"data", b"fact", b"LIST", b"cue ", b"plst", b"smpl", b"inst", b"note", b"labl", b"ltxt",
    b"bext", b"iXML", b"axml", b"chna", b"ds64", b"PEAK", b"_PMX", b"cart", b"levl", b"mext", b"umid",
    b"acid", b"strc", b"DISP", b"id3 ", b"ID3 ", b"afsp", b"slnt", b"wavl", b"link", b"dbmd", b"ubxt",
    b"COMM", b"SSND", b"MARK", b"INST", b"MIDI", b"AESD", b"APPL", b"COMT", b"NAME", b"AUTH", b"(c) ",
    b"ANNO", b"FVER", b"SAXL", b"CHAN", b"idx1", b"IDIT", b"ISFT",
];

/// One chunk.
struct Chunk {
    id: [u8; 4],
    at: u64,
    data_at: u64,
    end: u64,
}

/// Calls `each` with the chunks from `at` to `to`, and gives where they stop: there, past it for
/// one that a cut file ends inside, or before bytes that are no chunk.
fn chunks<S: Source + ?Sized>(
    source: &S,
    (mut at, to): (u64, u64),
    big_endian: bool,
    limits: &Limits,
    mut each: impl FnMut(Chunk) -> Result<(), Error>,
) -> Result<u64, Error> {
    let mut step = 0;
    while at < to {
        let head = read(source, at, 8)?;
        let size = if big_endian {
            be32(&head, 4)
        } else {
            le32(&head, 4)
        };
        let (Some(size), Some(id)) = (size, head.first_chunk::<4>()) else {
            return Ok(at);
        };
        if !id.iter().all(|b| (0x20..0x7F).contains(b)) {
            return Ok(at);
        }
        step += 1;
        limits.elements(step, at)?;
        let data_at = at.saturating_add(8);
        // A writer that couldn't go back, or a size kept elsewhere: the data runs to the end.
        let open = size == u32::MAX || (size == 0 && matches!(id, b"data" | b"SSND"));
        let end = if open {
            to
        } else {
            data_at.saturating_add(size.into())
        };
        each(Chunk {
            id: *id,
            at,
            data_at,
            end,
        })?;
        at = end.saturating_add(u64::from(!open && size % 2 == 1));
    }
    Ok(at)
}

/// Notes what in a WAV or AIFF file isn't a chunk its format has, and what follows the file's one
/// outer chunk, which ends at `end` where it says.
pub(super) fn audio<S: Source + ?Sized>(
    source: &S,
    big_endian: bool,
    end: Option<u64>,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<(), Error> {
    let size = source.size().unwrap_or(0);
    let end = end.unwrap_or(size).min(size);
    let stop = chunks(source, (12, end), big_endian, limits, |c| {
        chunk(&c, end, stray)
    })?;
    after(source, stop.min(size), stray)
}

/// Notes a chunk that is padding or that no format has.
fn chunk<S: Source + ?Sized>(c: &Chunk, to: u64, stray: &mut Stray<'_, S>) -> Result<(), Error> {
    if PADDING.contains(&&c.id) {
        stray.padding(c.data_at, c.end.min(to))
    } else if KNOWN.contains(&&c.id) || c.end > to {
        Ok(())
    } else {
        stray.block(Place::UnknownPart, c.at, c.end)
    }
}

/// Notes what in an AVI file, whose index lists the chunks of `data`, belongs to none of them.
pub(super) fn avi<S: Source + ?Sized>(
    source: &S,
    data: Vec<(u64, u64)>,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<(), Error> {
    let size = source.size().unwrap_or(0);
    // The parts, of which files past a gigabyte have several, then their chunks.
    let (mut parts, mut movies) = (Vec::new(), Vec::new());
    let mut stop = chunks(source, (0, size), false, limits, |c| {
        parts.push(c);
        Ok(())
    })?;
    if let Some(i) = parts.iter().position(|c| &c.id != b"RIFF") {
        stop = parts.get(i).map_or(stop, |c| c.at);
        parts.truncate(i);
    }
    for part in &parts {
        let to = part.end.min(size);
        let inner = part.data_at.saturating_add(4);
        let stop = chunks(source, (inner, to), false, limits, |c| {
            if &c.id == b"LIST" && read(source, c.data_at, 4)? == b"movi" {
                movies.push((c.data_at.saturating_add(4), c.end.min(to)));
            }
            chunk(&c, to, stray)
        })?;
        stray.block(Place::Between, stop, to)?;
    }
    let source = &Buffered::new(source);
    for (at, end) in gaps(&movies, data) {
        // Its lists, indexes and padding lie among them, and each chunk's own header.
        let stop = chunks(source, (at, end), false, limits, |c| {
            if PADDING.contains(&&c.id) {
                stray.padding(c.data_at, c.end.min(end))?;
            }
            Ok(())
        })?;
        stray.block(Place::MediaData, stop, end)?;
    }
    after(stray.source(), stop.min(size), stray)
}
