//! A fragmented MP4 file's fragments: what their samples last, and the samples themselves,
//! merged across the tracks by decode time as the movie atom's are, whatever order the file
//! holds them in. Each track walks the fragments on its own, one movie fragment held at a time,
//! so the merge holds a fragment's samples for each track, never the file's.

use std::io::{Seek, Write};
use std::iter::Peekable;

use pieria_core::{Buffered, Error, Limits, Source};
use pieria_mkv::{WriteError, Writer};
use pieria_mp4::{FragmentSample, Fragments, Movie, TimeRun};

use super::{Copied, with_data};
use crate::budget::Budget;

/// What a fragmented track's fragments hold, which its tables don't give.
pub(super) struct Fragmented {
    pub track: u32,
    /// Its samples' durations, as runs of equal durations.
    pub times: Vec<TimeRun>,
    /// Where its last sample ends, in its ticks.
    pub end: u64,
}

/// What each fragmented track's fragments hold, within `limits`.
pub(super) fn fragment_times<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    limits: &Limits,
) -> Result<Vec<Fragmented>, Error> {
    let mut out: Vec<Fragmented> = Vec::new();
    if !movie.fragmented {
        return Ok(out);
    }
    let mut runs = 0u64;
    for f in pieria_mp4::fragments(source, movie, limits) {
        let f = f?;
        let at = match out.iter().position(|t| t.track == f.track) {
            Some(at) => at,
            None => {
                out.push(Fragmented {
                    track: f.track,
                    times: Vec::new(),
                    end: 0,
                });
                out.len() - 1
            }
        };
        let Some(Fragmented { times, end, .. }) = out.get_mut(at) else {
            continue;
        };
        *end = (*end).max(f.sample.decode_time.saturating_add(u64::from(f.duration)));
        match times.last_mut() {
            Some(run) if run.duration == f.duration => run.count = run.count.saturating_add(1),
            _ => {
                runs += 1;
                limits.elements(runs, f.sample.offset)?;
                times.push(TimeRun {
                    count: 1,
                    duration: f.duration,
                });
            }
        }
    }
    Ok(out)
}

/// One track's samples in the fragments, in the order the file holds them.
struct OfTrack<'a, S: Source + ?Sized> {
    all: Fragments<'a, S>,
    track: u32,
}

impl<S: Source + ?Sized> Iterator for OfTrack<'_, S> {
    type Item = Result<FragmentSample, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.all
            .by_ref()
            .find(|f| f.as_ref().map_or(true, |f| f.track == self.track))
    }
}

/// The samples of the movie's fragments, each track's next taken in turn by the earliest decode
/// time, the first track listed first among equals, each track reading through a window of its
/// own.
pub(super) fn write_fragments<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    movie: &Movie,
    copied: &[Copied<'_>],
    writer: &mut Writer<W>,
    limits: &Limits,
    budget: &mut Budget,
) -> Result<(), WriteError> {
    if !movie.fragmented {
        return Ok(());
    }
    let mut heads: Vec<Peekable<OfTrack<'_, S>>> = copied
        .iter()
        .map(|c| {
            OfTrack {
                all: pieria_mp4::fragments(source, movie, limits),
                track: c.id,
            }
            .peekable()
        })
        .collect();
    let windows: Vec<Buffered<'_, S>> = copied.iter().map(|_| Buffered::new(source)).collect();
    while let Some(i) = earliest(copied, &mut heads)? {
        let (Some(c), Some(head), Some(window)) = (copied.get(i), heads.get_mut(i), windows.get(i))
        else {
            return Ok(());
        };
        let Some(Ok(f)) = head.next() else {
            continue;
        };
        if let Some(frame) = c.frame(&f.sample, u64::from(f.duration)) {
            writer.frame(with_data(window, frame, &f.sample, limits, budget)?)?;
        }
    }
    Ok(())
}

/// The track whose next fragment sample is decoded first, if any has one left.
fn earliest<S: Source + ?Sized>(
    copied: &[Copied<'_>],
    heads: &mut [Peekable<OfTrack<'_, S>>],
) -> Result<Option<usize>, Error> {
    let mut next: Option<(usize, i128)> = None;
    for (i, (c, head)) in copied.iter().zip(heads.iter_mut()).enumerate() {
        let sample = match head.peek() {
            Some(Ok(f)) => f.sample,
            Some(Err(_)) => return head.next().transpose().map(|_| None),
            None => continue,
        };
        let at = c.decode_ns(&sample);
        if next.is_none_or(|(_, best)| at < best) {
            next = Some((i, at));
        }
    }
    Ok(next.map(|(i, _)| i))
}
