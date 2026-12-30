//! A whole MP4 file of several tracks, not fragmented, as ffmpeg's `mp4` muxer writes one with
//! `+faststart` (observed, `docs/observations/trailer-levelling.md`): a file type box (`isom`,
//! version 0x200, compatible with `isom`, `iso2`, `avc1` for H.264, and `mp41`), a movie box
//! whose time scale is 1000 with each track's sample tables, then the samples in one media data
//! box, in chunks the caller lays out. The headers and tables follow Apple's QuickTime File
//! Format: durations (`stts`), composition offsets (`ctts`), sync samples (`stss`), chunks
//! (`stsc`, `stco` or `co64`) and sizes (`stsz`).

use pieria_core::Error;

use crate::boxes::Writer;
use crate::entry::{SampleEntry, VideoCodec};
use crate::init::{EditPlan, MATRIX, TrackSetup, check, movie_header, trak_in};

/// The movie's time scale, as ffmpeg's `mp4` muxer writes it.
pub const MOVIE_TIMESCALE: u32 = 1000;

/// One track of a whole file, its samples in decode order.
#[derive(Debug, Clone, Copy)]
pub struct WholeTrack<'a> {
    /// Its setup: ID, time scale, language and sample description.
    pub setup: &'a TrackSetup,
    /// Each sample's size in bytes.
    pub sizes: &'a [u32],
    /// Each sample's duration in the track's ticks.
    pub durations: &'a [u32],
    /// Each sample's composition offset in the track's ticks; empty for none.
    pub composition: &'a [i32],
    /// Whether each sample is a sync sample; empty when all are.
    pub sync: &'a [bool],
    /// Where each chunk starts in the file and how many samples it holds, in order.
    pub chunks: &'a [(u64, u32)],
    /// Where in the media the edit list starts showing it, in the track's ticks: an encoder's
    /// priming, or the first composition offset of video with reordered frames.
    pub media_start: u64,
    /// Ticks of the media not shown at its end beyond those before `media_start`: what an
    /// encoder's priming adds to its length (for AAC, the priming again), 0 for video, whose
    /// composition offset moves the frames without cutting any.
    pub trim: u64,
    /// How long the movie shows nothing of the track before it starts, in the track's ticks,
    /// written as an empty edit: sound that starts after the picture.
    pub delay: u64,
    /// A roll group every sample belongs to, as for AAC (`movie::Samples::roll`).
    pub roll: Option<i16>,
}

impl WholeTrack<'_> {
    fn duration(&self) -> u64 {
        self.durations.iter().map(|&d| u64::from(d)).sum()
    }

    /// Its edits in the movie's ticks and the media's.
    fn edit(&self) -> EditPlan {
        // To the nearest movie tick: a track 478.667 ms late starts at 479, not 478.
        let in_movie = |ticks: u64| {
            let per = u128::from(self.setup.timescale.max(1));
            let n = (u128::from(ticks) * u128::from(MOVIE_TIMESCALE) + per / 2) / per;
            u64::try_from(n).unwrap_or(u64::MAX)
        };
        EditPlan {
            empty: in_movie(self.delay),
            media_time: self.media_start,
            shown: self.duration().saturating_sub(self.trim),
        }
    }
}

/// The file type box of a whole MP4 file of `tracks`, as ffmpeg writes it.
pub fn file_type(tracks: &[WholeTrack<'_>]) -> Vec<u8> {
    let avc = tracks.iter().any(|t| {
        matches!(
            t.setup.entry,
            SampleEntry::Video {
                codec: VideoCodec::Avc { .. },
                ..
            }
        )
    });
    let av1 = tracks.iter().any(|t| t.setup.entry.av1());
    let mut w = Writer::with_capacity(32);
    // Writing a fixed box can't fail.
    let _ = w.boxed(b"ftyp", |w| {
        w.bytes(b"isom");
        w.u32(0x200);
        w.bytes(b"isom");
        if av1 {
            w.bytes(b"av01");
        }
        w.bytes(b"iso2");
        if avc {
            w.bytes(b"avc1");
        }
        w.bytes(b"mp41");
        Ok(())
    });
    w.into_bytes()
}

/// The movie box of a whole file of `tracks`. The movie lasts as long as its longest track
/// after its edit's start.
pub fn whole_movie(tracks: &[WholeTrack<'_>]) -> Result<Vec<u8>, Error> {
    whole_movie_shown(tracks, &[])
}

/// [`whole_movie`], the pictures of each track shown with the display matrix in its place in
/// `matrices`, as [`init_segment_shown`](crate::init_segment_shown) takes them.
pub fn whole_movie_shown(
    tracks: &[WholeTrack<'_>],
    matrices: &[[i32; 9]],
) -> Result<Vec<u8>, Error> {
    let setups: Vec<TrackSetup> = tracks.iter().map(|t| t.setup.clone()).collect();
    check(&setups)?;
    for t in tracks {
        let n = t.sizes.len();
        let counted: u64 = t.chunks.iter().map(|&(_, c)| u64::from(c)).sum();
        let mismatched = t.durations.len() != n
            || (!t.composition.is_empty() && t.composition.len() != n)
            || (!t.sync.is_empty() && t.sync.len() != n)
            || counted != n as u64;
        if mismatched || u32::try_from(n).is_err() {
            return Err(Error::Invalid {
                at: 0,
                what: "a track whose tables don't agree on its samples",
            });
        }
    }
    let longest = tracks
        .iter()
        .map(|t| {
            let edit = t.edit();
            let ticks = u128::from(edit.shown) * u128::from(MOVIE_TIMESCALE);
            let shown = u64::try_from(ticks / u128::from(t.setup.timescale.max(1)));
            edit.empty.saturating_add(shown.unwrap_or(u64::MAX))
        })
        .max()
        .unwrap_or(0);
    let mut w =
        Writer::with_capacity(1024 + tracks.iter().map(|t| t.sizes.len() * 16).sum::<usize>());
    w.boxed(b"moov", |w| {
        movie_header(w, &setups, MOVIE_TIMESCALE, longest)?;
        for (n, t) in tracks.iter().enumerate() {
            trak_in(
                w,
                (t.setup, matrices.get(n).unwrap_or(&MATRIX)),
                t.duration(),
                t.edit(),
                MOVIE_TIMESCALE,
                |w| tables(w, t),
            )?;
        }
        Ok(())
    })?;
    Ok(w.into_bytes())
}

/// A track's sample tables.
fn tables(w: &mut Writer, t: &WholeTrack<'_>) -> Result<(), Error> {
    let n = t.sizes.len() as u32;
    w.full(b"stts", 0, 0, |w| {
        let runs = runs(t.durations);
        w.u32(runs.len() as u32);
        for (count, value) in runs {
            w.u32(count);
            w.u32(value);
        }
        Ok(())
    })?;
    if t.composition.iter().any(|&c| c != 0) {
        let negative = t.composition.iter().any(|&c| c < 0);
        w.full(b"ctts", u8::from(negative), 0, |w| {
            let runs = runs(t.composition);
            w.u32(runs.len() as u32);
            for (count, value) in runs {
                w.u32(count);
                w.u32(value as u32);
            }
            Ok(())
        })?;
    }
    if t.sync.iter().any(|&s| !s) {
        w.full(b"stss", 0, 0, |w| {
            let numbers: Vec<u32> = (1..=n)
                .zip(t.sync)
                .filter_map(|(i, &sync)| sync.then_some(i))
                .collect();
            w.u32(numbers.len() as u32);
            for number in numbers {
                w.u32(number);
            }
            Ok(())
        })?;
    }
    w.full(b"stsc", 0, 0, |w| {
        let at = w.len();
        w.u32(0);
        let (mut entries, mut last) = (0u32, None);
        for (i, &(_, count)) in t.chunks.iter().enumerate() {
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
        w.u32(n);
        for &size in t.sizes {
            w.u32(size);
        }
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
        Some(roll) => crate::movie::roll_group(w, roll, n),
        None => Ok(()),
    }
}

/// Values as runs of equal ones: (count, value).
fn runs<T: Copy + PartialEq>(values: &[T]) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for &v in values {
        match out.last_mut() {
            Some((count, last)) if *last == v => *count += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
