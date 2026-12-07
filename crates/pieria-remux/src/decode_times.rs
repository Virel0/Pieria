//! Decode times for video whose container stores only presentation times, as Matroska does.
//!
//! Observed in ffmpeg's copies of Matroska H.264 and HEVC with B-frames into HLS, both MPEG-TS
//! and fMP4 (`docs/observations/remux-timing.md`), for a decoder that holds back R frames: the
//! n-th frame in decode order, from the R-th on, is given the (n - R)-th smallest presentation
//! time of the stream; the first R frames count back from the smallest by whole frame
//! durations, rounded to the stream's ticks. A frame's decode time then never comes after its
//! presentation time, and a keyframe that starts a closed group of pictures gets the same decode
//! time whether the copy starts at it or before it.
//!
//! At the start of the file, ffmpeg gives the first of those R frames R whole frame durations
//! before the smallest time, rounded, and each after it a frame's duration rounded down to whole
//! ticks later: at 30 fps in milliseconds, −67 and −34 ms rather than −67 and −33 ms
//! ([`DecodeTimes::at_file_start`]). Its copy from a later keyframe does the same there, so its
//! times differ from its copy from the start's; Pieria's copy from a later keyframe keeps the
//! times of its copy from the start ([`DecodeTimes::new`]).

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Works out decode times for frames handed over in decode order.
#[derive(Debug)]
pub struct DecodeTimes<T> {
    /// Frames the decoder holds back.
    reorder: usize,
    /// A frame's duration in ticks, as a fraction: numerator and denominator.
    frame: (i128, i128),
    /// Presentation times seen and not yet given out, smallest first.
    times: BinaryHeap<Reverse<i64>>,
    /// The first frames, waiting until the smallest presentation time is known.
    first: Vec<T>,
    /// How many frames have come.
    seen: usize,
    /// Whether the first frames step by whole ticks from the earliest, as ffmpeg's do at the
    /// start of a file, rather than each being rounded on its own.
    stepped: bool,
}

impl<T> DecodeTimes<T> {
    /// For a stream whose decoder holds back `reorder` frames, each lasting `numerator /
    /// denominator` ticks.
    pub fn new(reorder: u32, numerator: u64, denominator: u64) -> Self {
        Self {
            reorder: usize::try_from(reorder).unwrap_or(usize::MAX),
            frame: (i128::from(numerator), i128::from(denominator.max(1))),
            times: BinaryHeap::new(),
            first: Vec::new(),
            seen: 0,
            stepped: false,
        }
    }

    /// The same for a copy from the start of the file, whose first frames step by a frame's
    /// duration rounded down to whole ticks from the earliest, as ffmpeg's do.
    pub fn at_file_start(reorder: u32, numerator: u64, denominator: u64) -> Self {
        Self {
            stepped: true,
            ..Self::new(reorder, numerator, denominator)
        }
    }

    /// Takes the next frame in decode order with its presentation time, and gives back the
    /// frames whose decode times are now known, in decode order, each with its decode time.
    pub fn push(&mut self, pts: i64, frame: T) -> Vec<(i64, T)> {
        self.times.push(Reverse(pts));
        self.seen = self.seen.saturating_add(1);
        if self.seen <= self.reorder {
            self.first.push(frame);
            return Vec::new();
        }
        let mut out = self.release_first();
        if let Some(Reverse(smallest)) = self.times.pop() {
            out.push((smallest, frame));
        }
        out
    }

    /// Gives back the frames still waiting, at the stream's end.
    pub fn finish(&mut self) -> Vec<(i64, T)> {
        self.release_first()
    }

    /// The first frames, counted back from the smallest presentation time.
    fn release_first(&mut self) -> Vec<(i64, T)> {
        let Some(&Reverse(smallest)) = self.times.peek() else {
            return Vec::new();
        };
        let (num, den) = self.frame;
        let count = self.reorder;
        // Rounded to the nearest tick, halves away from zero.
        let rounded = |frames: usize| {
            let back = i128::try_from(frames).unwrap_or(0) * num;
            (2 * back + den) / (2 * den)
        };
        let earliest = i128::from(smallest) - rounded(count);
        let stepped = self.stepped;
        self.first
            .drain(..)
            .enumerate()
            .map(|(i, f)| {
                let at = if stepped {
                    earliest + i128::try_from(i).unwrap_or(0) * (num / den)
                } else {
                    i128::from(smallest) - rounded(count.saturating_sub(i))
                };
                (i64::try_from(at).unwrap_or(i64::MIN), f)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
