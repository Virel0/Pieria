//! Audio times on the 90 kHz clock, counted in samples where the container's clock is coarser
//! than the audio's, as ffmpeg's copies give them (`docs/observations/ts-audio-only.md`).
//!
//! Matroska stores times in milliseconds, so an AAC frame of 1,024 samples at 48 kHz, 21.33 ms,
//! is stored at 0, 21, 43, 64 ms. Observed in ffmpeg's MPEG-TS copies of such files, for codecs
//! whose frames hold a fixed number of samples (AAC, AC-3, MP3; not E-AC-3, whose frames vary):
//! the first frame's time is the stored one; each later frame is expected where the one before
//! ends, counted in samples, and keeps that time while it lies within half a stored tick of the
//! stored time, each bound rounded outwards to a whole sample. Expected up to one interval's
//! width beyond those bounds, it's moved to the nearer bound; further off (a gap, or frames
//! that overlap), it takes its stored time again, and counting starts over from there. The same
//! holds where the track counts in samples itself, as MP4's do, where it moves a frame by a
//! sample at most.

use crate::time::rescale;

/// The 90 kHz clock the times are given on.
const OUT: u32 = 90_000;

/// Works out the times of one audio track's frames, handed over in order.
#[derive(Debug)]
pub struct SampleTimes {
    /// The track's ticks per second.
    timescale: u32,
    /// Samples per second and per frame, where both are known.
    samples: Option<(u32, i64)>,
    /// Where the next frame is expected, in samples.
    next: Option<i64>,
}

impl SampleTimes {
    /// For a track counting `timescale` ticks a second, carrying audio at `rate` samples a
    /// second in frames of `frame` samples; times are the stored ones unless both are known.
    pub fn new(timescale: u32, rate: Option<u32>, frame: Option<i64>) -> Self {
        Self {
            timescale,
            samples: rate.filter(|&r| r > 0).zip(frame.filter(|&f| f > 0)),
            next: None,
        }
    }

    /// The time, in 90 kHz ticks, of the next frame, stored at `pts` ticks.
    pub fn next(&mut self, pts: i64) -> i64 {
        let stored = rescale(pts, self.timescale, OUT);
        let Some((rate, frame)) = self.samples else {
            return stored;
        };
        let (scale, rate_wide) = (i128::from(self.timescale.max(1)), i128::from(rate));
        let wide = i128::from(pts);
        // The samples that round to the stored time: within half a tick either side.
        let low = floor_div((2 * wide - 1) * rate_wide, 2 * scale);
        let high = ceil_div((2 * wide + 1) * rate_wide, 2 * scale);
        let width = high - low;
        let kept = self
            .next
            .map(i128::from)
            .filter(|&e| e >= low - width && e <= high + width);
        let (samples, time) = match kept {
            Some(e) => {
                let s = narrow(e.clamp(low, high));
                (s, rescale(s, rate, OUT))
            }
            None => (rescale(pts, self.timescale, rate), stored),
        };
        self.next = Some(samples.saturating_add(frame));
        time
    }
}

fn floor_div(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

fn ceil_div(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}

fn narrow(v: i128) -> i64 {
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}

#[cfg(test)]
mod tests;
