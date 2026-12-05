//! True peak by ITU-R BS.1770-5, Annex 2: each channel oversampled through an interpolating
//! filter, and the largest absolute value. The annex's steps are kept (oversample, filter, take
//! absolute values, keep the maximum) with a different filter, which the annex allows, built in
//! two stages so it can be long where length matters and short where it doesn't:
//!
//! 1. A 128-tap Kaiser-windowed sinc puts a value halfway between every two samples. Content
//!    near the top of the band is where a true peak hides and where short filters fall short:
//!    the annex's 48-tap example reads up to 1.4 dB under the band-limited peak of full-band
//!    noise, this one within 0.25 dB (`docs/decisions/loudness.md`).
//! 2. The doubled stream holds nothing above half its Nyquist frequency, so 8-tap filters
//!    oversample it again, enough to reach 192 kHz or more (four times at 48 kHz, six at
//!    44.1 kHz), as the annex asks.
//! 3. A parabola through the largest value and its two neighbours on that grid finds the top
//!    between them, so the grid's spacing costs nothing near Nyquist.
//!
//! The original samples are on the grid, so the true peak is never below the sample peak.

mod design;

use design::taps;

/// Taps of the half-sample filter, and the samples it reaches back (half of them).
const LONG: usize = 128;
const HALF: usize = LONG / 2;
/// The half-sample filter's Kaiser window parameter: lower keeps more of the band's top, higher
/// ripples less.
const LONG_BETA: f64 = 4.0;
/// Taps of the second stage's filters, and their Kaiser window parameter.
const SHORT: usize = 8;
const SHORT_BETA: f64 = 6.0;
/// The second stage's most phases: 16, reached below 6 kHz.
const MAX_PHASES: usize = 16;
/// The rate the grid reaches at least, below 96 kHz.
const TARGET: u64 = 192_000;
/// Samples per channel filtered at a time, so the scratch memory stays small however long the
/// blocks a meter is fed.
const CHUNK: usize = 512;

/// The true peak of every channel of a stream, a block at a time.
#[derive(Debug, Clone)]
pub(crate) struct TruePeak {
    /// The half-sample filter's first half; the second mirrors it.
    long: Vec<f32>,
    /// The second stage's filters, `SHORT` taps each, one per phase after the first (which is
    /// the doubled stream itself).
    short: Vec<f32>,
    channels: Vec<Channel>,
    scratch: Scratch,
}

/// What one channel carries from a chunk to the next.
#[derive(Debug, Clone)]
struct Channel {
    /// The last `LONG - 1` samples.
    samples: Vec<f32>,
    /// The last `SHORT - 1` values of the doubled stream.
    doubled: Vec<f32>,
    /// Samples waiting for a whole chunk.
    pending: Vec<f32>,
    top: Top,
}

/// The largest value on the grid so far, with its neighbours for the parabola.
#[derive(Debug, Clone, Copy, Default)]
struct Top {
    /// The value before the next one on the grid.
    previous: f32,
    largest: f32,
    before: f32,
    after: f32,
    /// Whether the value after the largest is still to come.
    waiting: bool,
}

#[derive(Debug, Clone, Default)]
struct Scratch {
    samples: Vec<f32>,
    halves: Vec<f32>,
    doubled: Vec<f32>,
    /// The second stage's values, `2 * CHUNK` per phase after the first.
    fine: Vec<f32>,
}

impl TruePeak {
    /// A meter for `channels` channels at `sample_rate` Hz (at least 1).
    pub(crate) fn new(sample_rate: u32, channels: usize) -> Self {
        let doubled = 2 * u64::from(sample_rate.max(1));
        let phases = TARGET.div_ceil(doubled).clamp(1, MAX_PHASES as u64) as usize;
        let long = taps(LONG, 0.5, LONG_BETA).into_iter().take(HALF).collect();
        let short = (1..phases)
            .flat_map(|p| taps(SHORT, p as f64 / phases as f64, SHORT_BETA))
            .collect();
        let channel = Channel {
            samples: vec![0.0; LONG - 1],
            doubled: vec![0.0; SHORT - 1],
            pending: Vec::new(),
            top: Top::default(),
        };
        Self {
            long,
            short,
            channels: vec![channel; channels],
            scratch: Scratch::default(),
        }
    }

    /// Measures `len` samples of each channel, from planar `samples` that hold at least that
    /// many for every channel.
    pub(crate) fn add(&mut self, samples: &[f32], len: usize) {
        let mut scratch = std::mem::take(&mut self.scratch);
        for (c, channel) in self.channels.iter_mut().enumerate() {
            let Some(own) = samples.get(c * len..(c + 1) * len) else {
                continue;
            };
            // Whole chunks, however the blocks are cut: short blocks would spend their time
            // setting the filters up.
            let mut rest = own;
            if !channel.pending.is_empty() {
                let (some, more) = rest.split_at(rest.len().min(CHUNK - channel.pending.len()));
                channel.pending.extend_from_slice(some);
                rest = more;
                if channel.pending.len() == CHUNK {
                    let pending = std::mem::take(&mut channel.pending);
                    filter(&self.long, &self.short, channel, &pending, &mut scratch);
                    channel.pending = pending;
                    channel.pending.clear();
                }
            }
            let (whole, left) = rest.as_chunks::<CHUNK>();
            for chunk in whole {
                filter(&self.long, &self.short, channel, chunk, &mut scratch);
            }
            channel.pending.extend_from_slice(left);
        }
        self.scratch = scratch;
    }

    /// The highest true peak of any channel so far, as a fraction of full scale: the audio
    /// measured, then silence, which the filters ring into for a few samples.
    pub(crate) fn peak(&self) -> f64 {
        let mut rest = self.clone();
        let silence = [0.0; LONG];
        for channel in &mut rest.channels {
            let pending = std::mem::take(&mut channel.pending);
            for samples in [pending.as_slice(), &silence] {
                filter(&rest.long, &rest.short, channel, samples, &mut rest.scratch);
            }
        }
        rest.channels
            .iter()
            .map(|c| f64::from(c.top.refined()))
            .fold(0.0, f64::max)
    }
}

/// Runs `samples`, at most `CHUNK` of them, through both stages for `channel`.
fn filter(long: &[f32], short: &[f32], channel: &mut Channel, samples: &[f32], s: &mut Scratch) {
    let len = samples.len();
    if len == 0 {
        return;
    }
    s.samples.clear();
    s.samples.extend_from_slice(&channel.samples);
    s.samples.extend_from_slice(samples);
    halves(long, &s.samples, len, &mut s.halves);
    // The doubled stream: each sample (as far back as the filter reaches ahead), then the value
    // halfway to the next.
    s.doubled.clear();
    s.doubled.extend_from_slice(&channel.doubled);
    let delayed = s.samples.get(HALF - 1..).unwrap_or_default();
    for (&sample, &half) in delayed.iter().zip(&s.halves) {
        s.doubled.extend([sample, half]);
    }
    let phases = short.len() / SHORT;
    s.fine.resize(phases * 2 * len, 0.0);
    for (filter, out) in short
        .as_chunks::<SHORT>()
        .0
        .iter()
        .zip(s.fine.chunks_exact_mut(2 * len))
    {
        convolve(filter, &s.doubled, out);
    }
    // The doubled stream's values in step with the second stage's, which sit after them.
    let on_grid = s.doubled.get(SHORT / 2 - 1..).unwrap_or_default();
    let on_grid = on_grid.get(..2 * len).unwrap_or_default();
    channel.top.update(on_grid, &s.fine, phases);
    keep_last(&mut channel.samples, &s.samples);
    keep_last(&mut channel.doubled, &s.doubled);
}

/// The value halfway between each pair of samples of `samples` (`LONG - 1` remembered, then
/// `len` new): the half-sample filter, whose taps are symmetric, so each pair of samples it
/// weighs alike is added first. Tap by tap over the whole chunk, which the compiler vectorizes.
fn halves(long: &[f32], samples: &[f32], len: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(len, 0.0);
    for (j, &[t0, t1, t2, t3]) in long.as_chunks::<4>().0.iter().enumerate() {
        let k = 4 * j;
        let from = |at: usize| samples.get(at..).unwrap_or_default();
        let early = from(k)
            .iter()
            .zip(from(k + 1))
            .zip(from(k + 2).iter().zip(from(k + 3)));
        let late = from(LONG - 1 - k)
            .iter()
            .zip(from(LONG - 2 - k))
            .zip(from(LONG - 3 - k).iter().zip(from(LONG - 4 - k)));
        for (o, (((a0, a1), (a2, a3)), ((b0, b1), (b2, b3)))) in out.iter_mut().zip(early.zip(late))
        {
            *o += t0 * (a0 + b0) + t1 * (a1 + b1) + t2 * (a2 + b2) + t3 * (a3 + b3);
        }
    }
}

/// Filters `input` with `taps`, writing as many values as `out` holds.
fn convolve(taps: &[f32], input: &[f32], out: &mut [f32]) {
    out.fill(0.0);
    for (k, &tap) in taps.iter().enumerate() {
        let input = input.get(k..).unwrap_or_default();
        for (o, &x) in out.iter_mut().zip(input) {
            *o += tap * x;
        }
    }
}

/// Keeps the last `kept.len()` values of `all` in `kept`.
fn keep_last(kept: &mut [f32], all: &[f32]) {
    let from = all.len().saturating_sub(kept.len());
    if let Some(last) = all.get(from..) {
        kept.copy_from_slice(last);
    }
}

impl Top {
    /// Takes in a chunk's grid, in time order: for each `i`, `on_grid[i]`, then each phase's
    /// value `fine[p * on_grid.len() + i]`.
    fn update(&mut self, on_grid: &[f32], fine: &[f32], phases: usize) {
        let n = on_grid.len();
        let highest = largest(on_grid).max(largest(fine));
        if highest <= self.largest && !self.waiting {
            // Nothing here beats the top: only the last value matters, as the next one's
            // neighbour.
            let last = if phases == 0 {
                on_grid.last()
            } else {
                fine.get(phases * n - 1)
            };
            self.previous = last.map_or(self.previous, |v| v.abs());
            return;
        }
        for i in 0..n {
            self.next(on_grid.get(i).copied().unwrap_or_default());
            for p in 0..phases {
                self.next(fine.get(p * n + i).copied().unwrap_or_default());
            }
        }
    }

    fn next(&mut self, value: f32) {
        let value = value.abs();
        if self.waiting {
            self.after = value;
            self.waiting = false;
        }
        if value > self.largest {
            self.largest = value;
            self.before = self.previous;
            self.waiting = true;
        }
        self.previous = value;
    }

    /// The top of the parabola through the largest value and its neighbours, which are no
    /// larger.
    fn refined(&self) -> f32 {
        let (l, m, r) = (self.before, self.largest, self.after);
        let curve = 2.0 * m - l - r;
        if curve > 0.0 {
            m + (l - r) * (l - r) / (8.0 * curve)
        } else {
            m
        }
    }
}

/// The largest absolute value of `values`, eight lanes at a time so the compiler vectorizes
/// it.
fn largest(values: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let (whole, rest) = values.as_chunks::<8>();
    for chunk in whole {
        for (lane, &v) in lanes.iter_mut().zip(chunk) {
            let v = v.abs();
            *lane = if v > *lane { v } else { *lane };
        }
    }
    let rest = rest.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    lanes.iter().fold(rest, |m, &v| m.max(v))
}

#[cfg(test)]
mod tests;
