//! Media fragments: a segment type box, a movie fragment (`moof`) with one track fragment per
//! track, and the samples' data in one `mdat` after it. These boxes are defined only in ISO's
//! paid standard; they're laid out as ffmpeg's HLS fMP4 chunks are, field by field, and only in
//! forms `pieria-mp4` reads (`docs/observations/fmp4-writing.md`).

use pieria_core::Error;

use crate::boxes::{Writer, too_large};

/// One sample (a frame) to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample<'a> {
    /// Its data, as the container stores it (length-prefixed NAL units for H.264 and HEVC).
    pub data: &'a [u8],
    /// How long it lasts, in the track's ticks: the next sample's decode time less its own.
    pub duration: u32,
    /// Its presentation time less its decode time, in the track's ticks.
    pub composition_offset: i32,
    /// Whether playback can start from it (a key frame; every audio frame).
    pub sync: bool,
}

/// A track's samples in one fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackRun<'a> {
    /// The track, by the ID its [`TrackSetup`](crate::TrackSetup) gave it.
    pub track_id: u32,
    /// The first sample's decode time, in the track's ticks: its time in the source plus any
    /// offset the stream is moved by. It's written as it is, so fragments can start anywhere.
    pub base_decode_time: u64,
    /// The samples, in decode order.
    pub samples: &'a [Sample<'a>],
}

/// The sample flags ffmpeg writes: a sync sample depends on no other; any other sample depends
/// on others and is marked as one playback can't start from (bit 0x10000, which `pieria-mp4`
/// reads).
const SYNC_FLAGS: u32 = 0x0200_0000;
const NON_SYNC_FLAGS: u32 = 0x0101_0000;

/// The track fragment header's flags: the base is the movie fragment's start, and a default
/// sample duration, size and flags follow.
const TFHD_FLAGS: u32 = 0x02_0038;

/// The track run's flags: a data offset, the first sample's flags, then per sample its duration,
/// size and composition offset.
const DATA_OFFSET: u32 = 0x1;
const FIRST_FLAGS: u32 = 0x4;
const DURATIONS: u32 = 0x100;
const SIZES: u32 = 0x200;
const COMPOSITION: u32 = 0x800;

/// The fragment with sequence number `sequence_number` holding `runs`, one per track, in that
/// order. Runs without samples are left out; a fragment with no samples at all is refused. In a
/// run, every sample after the first must be a sync sample or none may: HLS chunks start a
/// fragment at each key frame, and a run that changes after its first sample would need
/// per-sample flags, a form `pieria-mp4` doesn't read.
pub fn fragment(sequence_number: u32, runs: &[TrackRun<'_>]) -> Result<Vec<u8>, Error> {
    fragment_into(sequence_number, runs, Vec::new())
}

/// [`fragment`], written into `buffer` (emptied first) and given back, so a caller writing many
/// fragments can reuse one buffer's memory.
pub fn fragment_into(
    sequence_number: u32,
    runs: &[TrackRun<'_>],
    buffer: Vec<u8>,
) -> Result<Vec<u8>, Error> {
    let runs: Vec<Run<'_>> = runs
        .iter()
        .filter(|r| !r.samples.is_empty())
        .map(Run::new)
        .collect::<Result<_, _>>()?;
    check(&runs)?;
    let data_size = runs
        .iter()
        .try_fold(0u64, |sum, r| sum.checked_add(r.data_size));
    let data_size = data_size.ok_or_else(too_large)?;
    let capacity = usize::try_from(data_size).map_err(|_| too_large())?;
    let mut w = Writer::reusing(buffer, capacity.saturating_add(1024));
    w.boxed(b"styp", |w| {
        w.bytes(b"msdh");
        w.u32(0);
        w.bytes(b"msdhmsix");
        Ok(())
    })?;
    let moof = w.len();
    let mut offsets = Vec::with_capacity(runs.len());
    w.boxed(b"moof", |w| {
        w.full(b"mfhd", 0, 0, |w| {
            w.u32(sequence_number);
            Ok(())
        })?;
        for run in &runs {
            offsets.push(track_fragment(w, run)?);
        }
        Ok(())
    })?;
    // Each run's data offset counts from the movie fragment's start, past the mdat's header and
    // the runs before it.
    let mut at = u64::try_from(w.len().saturating_sub(moof)).map_err(|_| too_large())? + 8;
    for (run, slot) in runs.iter().zip(offsets) {
        let offset = i32::try_from(at).map_err(|_| too_large())?;
        w.patch_u32(slot, offset.cast_unsigned());
        at = at.saturating_add(run.data_size);
    }
    let mdat = u32::try_from(data_size.saturating_add(8)).map_err(|_| too_large())?;
    w.u32(mdat);
    w.bytes(b"mdat");
    for run in &runs {
        for sample in run.samples {
            w.bytes(sample.data);
        }
    }
    Ok(w.into_bytes())
}

/// A run with what its boxes need worked out.
struct Run<'a> {
    track_id: u32,
    base_decode_time: u64,
    samples: &'a [Sample<'a>],
    data_size: u64,
    /// The track fragment's defaults: the first sample's duration and size, and the flags of the
    /// samples after it (its own if it's alone).
    duration: u32,
    size: u32,
    flags: u32,
    /// The first sample's flags, written in the run when they differ from the default.
    first_flags: u32,
    /// The track run's version and flags.
    version: u8,
    trun_flags: u32,
}

impl<'a> Run<'a> {
    fn new(run: &TrackRun<'a>) -> Result<Self, Error> {
        let sizes: Vec<u32> = run
            .samples
            .iter()
            .map(|s| u32::try_from(s.data.len()).map_err(|_| too_large()))
            .collect::<Result<_, _>>()?;
        let flags_of = |s: &Sample<'_>| if s.sync { SYNC_FLAGS } else { NON_SYNC_FLAGS };
        let (first, rest) = run.samples.split_first().ok_or(Error::Invalid {
            at: 0,
            what: "a track run without samples",
        })?;
        let flags = rest.first().map_or(flags_of(first), flags_of);
        if rest.iter().any(|s| flags_of(s) != flags) {
            return Err(Error::Unsupported {
                at: 0,
                what: "a track run with a key frame after its first sample",
            });
        }
        let size = sizes.first().copied().unwrap_or(0);
        let mut trun_flags = DATA_OFFSET;
        if flags_of(first) != flags {
            trun_flags |= FIRST_FLAGS;
        }
        if run.samples.iter().any(|s| s.duration != first.duration) {
            trun_flags |= DURATIONS;
        }
        if sizes.iter().any(|&s| s != size) {
            trun_flags |= SIZES;
        }
        if run.samples.iter().any(|s| s.composition_offset != 0) {
            trun_flags |= COMPOSITION;
        }
        // Version 1 makes composition offsets signed; ffmpeg writes version 0 when none is
        // negative.
        let negative = run.samples.iter().any(|s| s.composition_offset < 0);
        Ok(Self {
            track_id: run.track_id,
            base_decode_time: run.base_decode_time,
            samples: run.samples,
            data_size: sizes.iter().map(|&s| u64::from(s)).sum(),
            duration: first.duration,
            size,
            flags,
            first_flags: flags_of(first),
            version: u8::from(negative),
            trun_flags,
        })
    }
}

fn check(runs: &[Run<'_>]) -> Result<(), Error> {
    let invalid = |what| Err(Error::Invalid { at: 0, what });
    if runs.is_empty() {
        return invalid("a fragment without samples");
    }
    for (i, run) in runs.iter().enumerate() {
        if run.track_id == 0 {
            return invalid("a track ID of 0");
        }
        if runs.iter().skip(i + 1).any(|r| r.track_id == run.track_id) {
            return invalid("two runs for the same track in one fragment");
        }
    }
    Ok(())
}

/// Writes a track fragment; returns where its run's data offset is, to fill in once the movie
/// fragment's size is known.
fn track_fragment(w: &mut Writer, run: &Run<'_>) -> Result<usize, Error> {
    let mut slot = 0;
    w.boxed(b"traf", |w| {
        w.full(b"tfhd", 0, TFHD_FLAGS, |w| {
            w.u32(run.track_id);
            w.u32(run.duration);
            w.u32(run.size);
            w.u32(run.flags);
            Ok(())
        })?;
        // Version 1: a 64-bit decode time, the only version ffmpeg writes.
        w.full(b"tfdt", 1, 0, |w| {
            w.u64(run.base_decode_time);
            Ok(())
        })?;
        w.full(b"trun", run.version, run.trun_flags, |w| {
            let count = u32::try_from(run.samples.len()).map_err(|_| too_large())?;
            w.u32(count);
            slot = w.len();
            w.u32(0);
            if run.trun_flags & FIRST_FLAGS != 0 {
                w.u32(run.first_flags);
            }
            for sample in run.samples {
                if run.trun_flags & DURATIONS != 0 {
                    w.u32(sample.duration);
                }
                if run.trun_flags & SIZES != 0 {
                    w.u32(u32::try_from(sample.data.len()).map_err(|_| too_large())?);
                }
                if run.trun_flags & COMPOSITION != 0 {
                    w.u32(sample.composition_offset.cast_unsigned());
                }
            }
            Ok(())
        })
    })?;
    Ok(slot)
}

#[cfg(test)]
mod tests;
