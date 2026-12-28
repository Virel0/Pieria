//! The first samples of a track, as far as the file holds them.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_mp4::Track;

use super::timing::Timing;
use crate::keyframes::held_by;

/// The most bytes of a first sample read, for the codecs that describe themselves only in
/// their frames. A first frame of any of them fits well within it.
const MAX_SAMPLE: u32 = 1 << 20;

/// The most bytes of an H.264 or HEVC track's first sample read for its SEI messages, which
/// come before its picture's data.
const SAMPLE_START: u32 = 64 * 1024;

/// The track's first `count` samples from its sample tables, each of a sensible size. A
/// fragmented track's fragments aren't read for this.
pub(super) fn first_samples<S: Source + ?Sized>(
    source: &S,
    t: &Track,
    count: usize,
    limits: &Limits,
) -> Result<Vec<Vec<u8>>, Error> {
    let mut out = Vec::new();
    for sample in pieria_mp4::samples(&t.sample_tables)?.take(count) {
        let sample = sample?;
        if sample.size == 0 || sample.size > MAX_SAMPLE {
            break;
        }
        let Some(data) = held(source, (sample.offset, sample.size), limits)? else {
            break;
        };
        out.push(data);
    }
    Ok(out)
}

/// The `size` bytes at `offset`, unless the file ends before them, as one cut short does.
pub(super) fn held<S: Source + ?Sized>(
    source: &S,
    (offset, size): (u64, u32),
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    if !held_by(source)(offset, size) {
        return Ok(None);
    }
    let mut data = vec![0; limits.allocation(u64::from(size), offset)?];
    read_exact_at(source, offset, &mut data)?;
    Ok(Some(data))
}

/// The track's first sample, from its tables or its first fragment, if it has one of a
/// sensible size.
pub(super) fn first_sample<S: Source + ?Sized>(
    source: &S,
    timing: &Timing,
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    let Some((offset, size)) = timing.first else {
        return Ok(None);
    };
    if size == 0 || size > MAX_SAMPLE {
        return Ok(None);
    }
    held(source, (offset, size), limits)
}

/// The first [`SAMPLE_START`] bytes of the track's first sample, from its tables or its first
/// fragment, or all of it if it's shorter.
pub(super) fn sample_start<S: Source + ?Sized>(
    source: &S,
    timing: &Timing,
    limits: &Limits,
) -> Result<Option<Vec<u8>>, Error> {
    let Some((offset, size)) = timing.first else {
        return Ok(None);
    };
    let size = size.min(SAMPLE_START);
    if size == 0 {
        return Ok(None);
    }
    held(source, (offset, size), limits)
}
