//! A whole MP4 file of video and audio, not fragmented, with its movie box before the samples
//! (ffmpeg's `+faststart`), as ffmpeg writes one (`docs/observations/mp4-whole-file.md`): a file
//! type box, a movie box whose tracks' sample tables find every sample, then the samples in one
//! media data box. Each track's headers are those [`crate::init_segment`] writes; the tables are
//! the caller's samples, sizes, durations, keyframes and chunks.
//!
//! The movie counts in a time scale every track's divides, where one fits 32 bits, and each
//! track lasts as long as its edit, which skips the priming an audio encoder put first.

use pieria_core::Error;

use crate::boxes::Writer;
use crate::init::{TrackSetup, check, movie_header, trak};
use crate::movie::roll_group;

/// The movie's time scale where no common one fits 32 bits.
const FALLBACK_TIMESCALE: u32 = 1000;

/// One track of a whole file: its setup and where its samples are.
#[derive(Debug, Clone, Copy)]
pub struct WholeTrack<'a> {
    /// Its headers and sample description.
    pub setup: &'a TrackSetup,
    /// Each sample's size in bytes, in order.
    pub sizes: &'a [u32],
    /// Each sample's duration in the track's ticks, in order, as many as `sizes`.
    pub durations: &'a [u32],
    /// The samples playback can start from, numbered from 1; `None` where every one can.
    pub sync: Option<&'a [u32]>,
    /// Each chunk in order: where it starts in the file, and how many samples it holds.
    pub chunks: &'a [(u64, u32)],
    /// Ticks at the start the edit list skips: an audio encoder's priming.
    pub skip: u64,
    /// Ticks the track starts after the movie does, as an empty edit before its own; 0 for
    /// none.
    pub delay: u64,
    /// A roll group every sample belongs to, as for AAC (see [`crate::Samples::roll`]).
    pub roll: Option<i16>,
}

/// The file type box (`ftyp`) of a video file: brand `isom`, version 0x200, compatible with
/// `isom`, `iso2`, `avc1` for H.264, and `mp41`, as ffmpeg writes it.
pub fn video_file_type(avc: bool) -> Vec<u8> {
    let mut w = Writer::with_capacity(32);
    // Writing a fixed box can't fail.
    let _ = w.boxed(b"ftyp", |w| {
        w.bytes(b"isom");
        w.u32(0x200);
        w.bytes(b"isomiso2");
        if avc {
            w.bytes(b"avc1");
        }
        w.bytes(b"mp41");
        Ok(())
    });
    w.into_bytes()
}

/// The movie box (`moov`) of a file of `tracks`, their samples where their chunks say.
/// Refused: tracks whose tables disagree (other counts of sizes, durations and samples in
/// chunks), and tracks [`crate::init_segment`] refuses.
pub fn whole_movie(tracks: &[WholeTrack<'_>]) -> Result<Vec<u8>, Error> {
    let setups: Vec<TrackSetup> = tracks.iter().map(|t| t.setup.clone()).collect();
    check(&setups)?;
    for t in tracks {
        let in_chunks: u64 = t.chunks.iter().map(|&(_, n)| u64::from(n)).sum();
        if t.sizes.len() != t.durations.len() || in_chunks != t.sizes.len() as u64 {
            return Err(Error::Invalid {
                at: 0,
                what: "a track whose sizes, durations and chunks disagree",
            });
        }
    }
    let timescale = movie_timescale(tracks.iter().map(|t| t.setup.timescale));
    let duration = tracks
        .iter()
        .map(|t| {
            let shown = total(t.durations)
                .saturating_sub(t.skip)
                .saturating_add(t.delay);
            let movie =
                u128::from(shown) * u128::from(timescale) / u128::from(t.setup.timescale.max(1));
            u64::try_from(movie).unwrap_or(u64::MAX)
        })
        .max()
        .unwrap_or(0);
    let bytes: usize = tracks.iter().map(|t| t.sizes.len() * 12 + 1024).sum();
    let mut w = Writer::with_capacity(bytes);
    w.boxed(b"moov", |w| {
        movie_header(w, &setups, timescale, duration)?;
        for t in tracks {
            let lasts = total(t.durations);
            trak(w, t.setup, (lasts, t.skip, t.delay), timescale, |w| {
                tables(w, t)
            })?;
        }
        Ok(())
    })?;
    Ok(w.into_bytes())
}

fn total(durations: &[u32]) -> u64 {
    durations.iter().map(|&d| u64::from(d)).sum()
}

/// The smallest time scale every one of `scales` divides, where it fits 32 bits.
fn movie_timescale(scales: impl Iterator<Item = u32>) -> u32 {
    let mut common: u64 = 1;
    for s in scales {
        let s = u64::from(s.max(1));
        common = common / gcd(common, s) * s;
        if common > u64::from(u32::MAX) {
            return FALLBACK_TIMESCALE;
        }
    }
    u32::try_from(common).unwrap_or(FALLBACK_TIMESCALE)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// A track's sample tables: durations (`stts`, runs of one duration), keyframes (`stss`, where
/// not every sample is one), chunks (`stsc`, runs of one count), sizes (`stsz`), the chunks'
/// offsets (`stco`, or `co64` past 32 bits), and the roll group, if any.
fn tables(w: &mut Writer, t: &WholeTrack<'_>) -> Result<(), Error> {
    let runs = runs(t.durations);
    w.full(b"stts", 0, 0, |w| {
        w.u32(runs.len() as u32);
        for &(count, duration) in &runs {
            w.u32(count);
            w.u32(duration);
        }
        Ok(())
    })?;
    if let Some(sync) = t.sync {
        w.full(b"stss", 0, 0, |w| {
            w.u32(sync.len() as u32);
            sync.iter().for_each(|&n| w.u32(n));
            Ok(())
        })?;
    }
    let counts: Vec<u32> = t.chunks.iter().map(|&(_, n)| n).collect();
    w.full(b"stsc", 0, 0, |w| {
        let at = w.len();
        w.u32(0);
        let mut entries = 0u32;
        let mut last = None;
        for (i, &count) in counts.iter().enumerate() {
            if last != Some(count) {
                w.u32(i as u32 + 1);
                w.u32(count);
                w.u32(1); // the sample description
                entries += 1;
                last = Some(count);
            }
        }
        w.patch_u32(at, entries);
        Ok(())
    })?;
    w.full(b"stsz", 0, 0, |w| {
        w.u32(0); // no common size
        w.u32(t.sizes.len() as u32);
        t.sizes.iter().for_each(|&s| w.u32(s));
        Ok(())
    })?;
    let wide = t.chunks.iter().any(|&(at, _)| at > u64::from(u32::MAX));
    w.full(if wide { b"co64" } else { b"stco" }, 0, 0, |w| {
        w.u32(t.chunks.len() as u32);
        for &(at, _) in t.chunks {
            if wide {
                w.u64(at);
            } else {
                w.u32(at as u32);
            }
        }
        Ok(())
    })?;
    match t.roll {
        Some(roll) => roll_group(w, roll, t.sizes.len() as u32),
        None => Ok(()),
    }
}

/// Durations as runs of one value: (count, duration).
fn runs(durations: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &d in durations {
        match out.last_mut() {
            Some((count, last)) if *last == d => *count += 1,
            _ => out.push((1, d)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
