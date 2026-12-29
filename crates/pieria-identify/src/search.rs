//! Looking for media past other data at a file's start.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Report, id3_end, probe};

use crate::part::{Part, read};
use crate::{Depth, signature};

/// How far in media is looked for, by how much of the file is read.
const NEAR: u64 = 1024 * 1024;
const FAR: u64 = 64 * 1024 * 1024;

/// How many places that look like a start are tried: each try may read some megabytes.
const TRIES: usize = 16;

/// How much is searched at once, and how much more is read to know a start by.
const BLOCK: usize = 256 * 1024;
const AHEAD: usize = 8 * 1024;

/// Where the first media Pieria reads starts, past byte 0, and what the probe says of it; `None`
/// where none is near.
pub(crate) fn media<S: Source + ?Sized>(
    source: &S,
    size: u64,
    depth: Depth,
    limits: &Limits,
) -> Result<Option<(u64, Report)>, Error> {
    // An ID3v2 tag's pictures take more than the search does.
    let tag = id3_end(&read(source, 0, 10)?).unwrap_or(0);
    let far = match depth {
        Depth::StartAndEnd => NEAR,
        Depth::Everything => FAR,
    };
    let end = size.min(tag.saturating_add(far));
    let (mut from, mut tries) = (tag, 0);
    while from < end {
        let block = read(source, from, BLOCK + AHEAD)?;
        for at in 0..block.len().min(BLOCK) {
            let offset = from.saturating_add(at as u64);
            if offset == 0 || offset >= end || !starts(block.get(at..).unwrap_or_default()) {
                continue;
            }
            match probe(&Part::new(source, offset, size), limits) {
                Ok(report) => return Ok(Some((offset, report))),
                Err(e @ Error::Read { .. }) => return Err(e),
                Err(_) => tries += 1,
            }
            if tries == TRIES {
                return Ok(None);
            }
        }
        from = from.saturating_add(BLOCK as u64);
    }
    Ok(None)
}

/// Whether `data` starts like a media file, by more than one sign where a sign is short.
fn starts(data: &[u8]) -> bool {
    let sync = |at: usize| data.get(at) == Some(&0x47);
    match data {
        [0x1A, 0x45, 0xDF, 0xA3, ..]
        | [b'O', b'g', b'g', b'S', ..]
        | [b'f', b'L', b'a', b'C', ..]
        | [0, 0, 1, 0xBA, ..] => true,
        [b'R', b'I', b'F', b'F', ..] => signature::start(data).is_some(),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => signature::start(data).is_some(),
        [0x47, ..] => (1..8).all(|i| sync(i * 188)),
        [_, _, _, _, 0x47, ..] => (1..8).all(|i| sync(4 + i * 192)),
        [0xFF, ..] => frames(data),
        _ => false,
    }
}

/// Whether MPEG audio frames, or ADTS's, follow one another from the start of `data`.
fn frames(data: &[u8]) -> bool {
    let length = |data: &[u8]| {
        let mpeg = pieria_mp3::Header::parse(data).map(|h| h.frame_length());
        mpeg.or_else(|_| pieria_headers::aac::parse_adts(data).map(|h| h.frame_length))
            .ok()
            .filter(|n| *n > 0)
    };
    let mut rest = data;
    (0..4).all(|_| match length(rest) {
        Some(n) => {
            rest = rest.get(n..).unwrap_or_default();
            true
        }
        None => false,
    })
}

#[cfg(test)]
mod tests;
