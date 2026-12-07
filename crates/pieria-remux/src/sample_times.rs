//! Audio times on the 90 kHz clock, counted in samples where the container's clock is coarser
//! than the audio's, as ffmpeg's copies give them (`docs/observations/ts-audio-only.md`).
//!
//! Matroska stores times in milliseconds, so an AAC frame of 1,024 samples at 48 kHz, 21.33 ms, is
//! stored at 0, 21, 43, 64 ms. Observed in ffmpeg's MPEG-TS copies of such files, for codecs whose
//! frames hold a fixed number of samples (AAC, AC-3, MP3; not E-AC-3, whose frames vary): the first
//! frame is expected at 0, so it keeps its stored time unless that's within the rule's reach of 0;
//! each later frame is expected where the one before ends, counted in samples, and keeps that time
//! while it lies within half a stored tick of the stored time, each bound rounded outwards to a
//! whole sample. Expected up to one interval's width beyond those bounds, it's moved to the nearer
//! bound; further off (a gap, or frames that overlap), it takes its stored time again, and counting
//! starts over from there. The same holds where the track counts in samples itself, as MP4's do,
//! where it moves a frame by a sample at most.

use pieria_probe::{Details, Stream};

use crate::Packet;
use crate::audio_ts::samples_per_frame;
use crate::time::rescale;

/// The 90 kHz clock MPEG-TS gives times on.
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
    /// The ticks per second the times are given in.
    out: u32,
}

impl SampleTimes {
    /// For a track counting `timescale` ticks a second, carrying audio at `rate` samples a
    /// second in frames of `frame` samples; times are the stored ones unless both are known.
    /// Times are given in 90 kHz ticks.
    pub fn new(timescale: u32, rate: Option<u32>, frame: Option<i64>) -> Self {
        Self::on_clock(timescale, rate, frame, OUT)
    }

    /// The same, the times given in ticks of a clock with `out` a second.
    pub fn on_clock(timescale: u32, rate: Option<u32>, frame: Option<i64>, out: u32) -> Self {
        Self {
            timescale,
            samples: rate.filter(|&r| r > 0).zip(frame.filter(|&f| f > 0)),
            // ffmpeg expects the first frame at 0: one stored within the rule's reach of 0, as
            // audio stored at 1 ms is, is moved to the bound, 0.5 ms.
            next: Some(0),
            out,
        }
    }

    /// The time, in the output clock's ticks, of the next frame, stored at `pts` ticks.
    pub fn next(&mut self, pts: i64) -> i64 {
        let stored = rescale(pts, self.timescale, self.out);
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
                (s, rescale(s, rate, self.out))
            }
            None => (rescale(pts, self.timescale, rate), stored),
        };
        self.next = Some(samples.saturating_add(frame));
        time
    }
}

/// A stream's sample rate and the samples each of its frames holds, where the codec's frames all
/// hold the same (AAC, AC-3, MP3): what [`crate::Tracks::audio_samples`] takes, so a copy counts
/// the stream's times in samples, as ffmpeg's copies do.
pub fn audio_samples(stream: &Stream) -> Option<(u32, i64)> {
    let Details::Audio(a) = &stream.details else {
        return None;
    };
    a.sample_rate
        .filter(|&r| r > 0)
        .zip(samples_per_frame(stream))
}

/// The clock a track counted in samples is given on: one whose ticks hold both the track's
/// stored ticks and its samples exactly, so each writer rounds either to its own clock as it
/// would from the clock it came in. None when the samples aren't known or no such clock fits.
pub(crate) fn counted_clock(timescale: u32, samples: Option<(u32, i64)>) -> Option<u32> {
    let (rate, _) = samples?;
    let (a, b) = (u64::from(timescale.max(1)), u64::from(rate.max(1)));
    let mut gcd = (a, b);
    while gcd.1 != 0 {
        gcd = (gcd.1, gcd.0 % gcd.1);
    }
    u32::try_from(a / gcd.0 * b).ok()
}

/// A copy's audio times counted in samples, on a clock holding both the track's stored ticks and
/// its samples ([`counted_clock`]).
#[derive(Debug)]
pub(crate) struct Counted {
    times: SampleTimes,
    /// How many of the clock's ticks make one of the track's.
    factor: i64,
}

impl Counted {
    /// For a track counting `timescale` ticks a second, whose samples are `(rate, frame)`;
    /// none where no clock holds both.
    pub(crate) fn new(timescale: u32, (rate, frame): (u32, i64)) -> Option<Self> {
        let stored = timescale.max(1);
        let out = counted_clock(stored, Some((rate, frame)))?;
        Some(Self {
            times: SampleTimes::on_clock(stored, Some(rate), Some(frame), out),
            factor: i64::from(out / stored),
        })
    }

    /// Moves `packet` onto the clock, its presentation time counted in samples. Its decode time
    /// stays the stored one, which places it among the segments, so a copy from a later
    /// keyframe, which counts again, puts every frame in the segment a copy from the start does.
    pub(crate) fn count(&mut self, packet: &mut Packet) {
        let pts = self.times.next(packet.pts);
        self.keep(packet);
        packet.pts = pts;
    }

    /// Moves `packet` onto the clock with its stored times, uncounted.
    pub(crate) fn keep(&self, packet: &mut Packet) {
        let wide = |t: i64| t.saturating_mul(self.factor);
        packet.pts = wide(packet.pts);
        packet.dts = wide(packet.dts);
        let factor = u64::try_from(self.factor).unwrap_or(1);
        packet.duration = packet.duration.map(|d| d.saturating_mul(factor));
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
