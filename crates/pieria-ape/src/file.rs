// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! Finding a Monkey's Audio file's header and frames. The file may start with an ID3v2 tag, and
//! end with the end of the file the audio came from and tags, which nothing here needs: a frame
//! ends where its samples do, whatever follows it.

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::header::{self, Header, Info};

/// How much of the file is read for the header; from the file's start, and again from the
/// marker where a tag is before it.
const HEAD: usize = 4096;
/// How far past an ID3v2 tag to look for the marker, as some tags are followed by zeros their
/// size doesn't count.
const SEARCH: usize = 64 * 1024;
/// What a frame may take past its samples' size as PCM: its checksum and codes, and samples that
/// only get longer, as noise does.
const SPARE: u64 = 4096;

/// A Monkey's Audio file, opened: what its header says, and where its frames are.
#[derive(Debug, Clone)]
pub struct File {
    /// What the header says of the audio.
    pub info: Info,
    /// Where each frame starts in the file, in order.
    starts: Vec<u64>,
    /// Where the frames and what is stored of the original file's end are over, if the header
    /// says, as it does from version 3.98 on. Tags may follow.
    pub end: Option<u64>,
    /// The file's length, if the source knows it.
    size: Option<u64>,
}

/// Where a frame's data is in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// Where to start reading, up to three bytes before the frame: a frame's bytes are the
    /// bytes, highest first, of little-endian 32-bit words that run on from the first frame's.
    pub(crate) from: u64,
    /// How many of the bytes read, once the words are turned round, are before the frame.
    pub(crate) skip: usize,
    /// How many bytes to read, or as many as the file still has.
    pub(crate) len: usize,
    /// Samples per channel the frame decodes to.
    pub(crate) samples: usize,
}

impl File {
    /// Where frame `index` is; `None` past the last, or where its data would take more memory
    /// than `limits` allow.
    pub(crate) fn frame(&self, index: u32, limits: &Limits) -> Option<Result<Span, Error>> {
        let at = usize::try_from(index).ok()?;
        let start = *self.starts.get(at)?;
        let first = *self.starts.first()?;
        let skip = start.saturating_sub(first) % 4;
        let from = start - skip;
        let samples = self.info.samples_in(index);
        // Where the last frame ends isn't stored: tags and the end of the original file follow.
        let end = match self.starts.get(at + 1) {
            Some(&next) => next,
            None => {
                let pcm = u64::from(samples) * self.info.block_bytes() as u64;
                let most = start.saturating_add(pcm + pcm / 2 + SPARE);
                self.size.map_or(most, |size| most.min(size.max(start)))
            }
        };
        // The word the frame ends in, whole.
        let len = (end - from).next_multiple_of(4);
        Some(limits.allocation(len, start).map(|len| Span {
            from,
            skip: skip as usize,
            len,
            samples: samples as usize,
        }))
    }
}

/// Opens the Monkey's Audio file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<File, Error> {
    let mut head = vec![0u8; HEAD];
    let got = read_up_to(source, 0, &mut head)?;
    let start = after_id3(head.get(..got).unwrap_or_default());
    let at = if start == 0 && head.starts_with(b"MAC") {
        0
    } else {
        find(source, start)?
    };
    let got = read_up_to(source, at, &mut head)?;
    let head = head.get(..got).unwrap_or_default();
    if !starts(head) {
        return Err(NOT_FOUND);
    }
    let Header {
        mut info,
        seek_at,
        seek_elements,
        stored_at,
        stored,
        end,
    } = Header::parse(head, at)?;
    if seek_elements < info.frames {
        return Err(Error::Invalid {
            at,
            what: "a Monkey's Audio seek table with fewer entries than frames",
        });
    }
    let stored_head = usize::try_from(stored_at).ok().and_then(|from| {
        let end = from.saturating_add(stored as usize).min(head.len());
        head.get(from..end)
    });
    info.mask = header::mask(stored_head.unwrap_or_default());
    Ok(File {
        info,
        starts: seek_table(source, at, at + seek_at, info.frames, limits)?,
        end: end.and_then(|end| end.checked_add(at)),
        size: source.size(),
    })
}

/// What is said of a file that isn't Monkey's Audio.
const NOT_FOUND: Error = Error::Invalid {
    at: 0,
    what: "no Monkey's Audio header",
};

/// Whether `data` starts with the marker of a Monkey's Audio file, that of float files included.
fn starts(data: &[u8]) -> bool {
    data.starts_with(b"MAC ") || data.starts_with(b"MACF")
}

/// Where the ID3v2 tag `head` starts with ends, or 0 without one.
fn after_id3(head: &[u8]) -> u64 {
    let Some(&[b'I', b'D', b'3', _, _, flags, a, b, c, d]) = head.first_chunk::<10>() else {
        return 0;
    };
    let size = [a, b, c, d]
        .iter()
        .fold(0u64, |size, &byte| size << 7 | u64::from(byte & 0x7F));
    size + if flags & 0x10 != 0 { 20 } else { 10 }
}

/// Where the marker is from `start` on.
fn find<S: Source + ?Sized>(source: &S, start: u64) -> Result<u64, Error> {
    let mut window = vec![0u8; SEARCH];
    let got = read_up_to(source, start, &mut window)?;
    window
        .get(..got)
        .unwrap_or_default()
        .windows(4)
        .position(starts)
        .map(|i| start + i as u64)
        .ok_or(NOT_FOUND)
}

/// The `frames` frame starts in the seek table at `from`, each counted from the file's marker,
/// at `marker`. They're stored in 32 bits: one less than the one before is 4 GiB further on.
fn seek_table<S: Source + ?Sized>(
    source: &S,
    marker: u64,
    from: u64,
    frames: u32,
    limits: &Limits,
) -> Result<Vec<u64>, Error> {
    let bytes = u64::from(frames) * 4;
    // No table is longer than its file, so a wrong count isn't believed.
    if source.size().is_some_and(|size| from + bytes > size) {
        return Err(Error::Truncated { at: from });
    }
    limits.allocation(bytes * 2, from)?;
    let mut table = vec![0u8; limits.allocation(bytes, from)?];
    read_exact_at(source, from, &mut table)?;
    let (entries, _) = table.as_chunks::<4>();
    let (mut high, mut last) = (marker, 0);
    Ok(entries
        .iter()
        .map(|entry| {
            let start = u32::from_le_bytes(*entry);
            if start < last {
                high += 1 << 32;
            }
            last = start;
            high + u64::from(start)
        })
        .collect())
}

/// Reads what there is at `at` into `buf`, up to its length.
pub(crate) fn read_up_to<S: Source + ?Sized>(
    source: &S,
    at: u64,
    buf: &mut [u8],
) -> Result<usize, Error> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        let offset = at.saturating_add(got as u64);
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}

#[cfg(test)]
mod tests;
