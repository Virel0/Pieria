//! A true-peak limiter: audio held under a ceiling between its samples as well as at them
//! (`docs/decisions/trailer-levelling.md`), written from general signal-processing practice: a
//! look-ahead limiter whose gain never lets a peak it sees through.
//!
//! - **Peaks:** each sample's peak is the largest, over its channels, of the sample and of the
//!   signal at each eighth of the way to each neighbour, worked out by 128-tap Kaiser-windowed
//!   sincs (β 4, as `pieria-loudness`'s true-peak meter's long filter), each phase scaled to
//!   unity gain: the true peak, oversampled eight times where ITU-R BS.1770's annex 2 asks for
//!   four. The limiter aims [`HEADROOM_DB`] under the ceiling, for the ringing at sharp onsets
//!   near the top of the band that no filter of workable length reads in full. Samples that
//!   aren't finite numbers count as silence.
//! - **Gain:** each sample needs at most `ceiling / peak`. The gain applied is the least of the
//!   needs over the look-ahead before it, held there and let back up towards 1 over the release
//!   time, then averaged over the look-ahead after it: every sample comes out at or under the
//!   ceiling, and the gain moves smoothly, so it adds no clicks.
//! - **Delay:** the output is the input delayed by the look-ahead, which [`Limiter::finish`]
//!   hands out at the end; what comes out lines up with what went in.

use std::collections::VecDeque;

/// How far ahead the limiter looks, in seconds: the time its gain takes to come down.
const LOOKAHEAD: f64 = 0.005;

/// How long its gain takes to rise back most of the way (1 − 1/e), in seconds.
const RELEASE: f64 = 0.1;

/// Taps on each side of a point between samples, for its interpolation.
const SIDE: usize = 64;

/// Points between two samples whose values are worked out: each eighth of the way.
const PHASES: usize = 7;

/// The Kaiser window's β.
const BETA: f64 = 4.0;

/// How far under the ceiling the limiter aims, in decibels. A sharp onset of content near the
/// top of the band rings between its samples further out than any filter of workable length
/// reaches (a full-scale 21 kHz burst after a quiet stretch peaked 0.16 dB over what 128 taps
/// read, by a sinc 8,000 samples long); aiming this much lower keeps such edges under the
/// ceiling, and steady audio this little under it.
const HEADROOM_DB: f32 = 0.2;

/// Limits planar `f32` audio of a fixed channel count, a block at a time.
#[derive(Debug)]
pub struct Limiter {
    channels: usize,
    ceiling: f32,
    /// Look-ahead in samples, at least 1.
    lookahead: usize,
    /// How much of the gap to 1 the gain closes each sample when released.
    release: f64,
    /// Each phase's taps (an eighth, a quarter … seven eighths past a sample), `2 × SIDE` each.
    taps: [[f32; 2 * SIDE]; PHASES],
    /// The last `2 × SIDE` samples of each channel, for the interpolation, written twice over
    /// (at `at` and `at + 2 × SIDE`) so the window is always one slice, oldest first, from
    /// `at + 1`.
    history: Vec<[f32; 4 * SIDE]>,
    /// Where the newest sample of each channel's history was written.
    at: usize,
    /// The most a phase's taps can multiply a sample's size by: where a window's largest sample
    /// times this stays under the ceiling, no point between can pass it.
    gain_bound: f32,
    /// The samples waiting for their gain, frames of `channels`, oldest first.
    delayed: VecDeque<f32>,
    /// The needs of the samples not yet past the look-ahead's least, with their index: a
    /// rising run, so its front is the least.
    least: VecDeque<(u64, f32)>,
    /// The released gains of the last `lookahead` samples, and their sum.
    recent: VecDeque<f64>,
    sum: f64,
    /// The gain before release's last step.
    held: f64,
    /// Samples seen.
    seen: u64,
    /// The largest point between the last two samples whose peak was worked out.
    last_between: f32,
    /// The needs of the samples waiting in `delayed` whose need is known, oldest first.
    needs: VecDeque<f32>,
}

impl Limiter {
    /// A limiter for `channels` channels at `rate` Hz holding the true peak under `ceiling`, a
    /// fraction of full scale.
    pub fn new(rate: u32, channels: u8, ceiling: f32) -> Self {
        let rate = f64::from(rate.max(1));
        let lookahead = ((LOOKAHEAD * rate).round() as usize).max(1);
        let mut taps = [[0f32; 2 * SIDE]; PHASES];
        for (p, phase) in taps.iter_mut().enumerate() {
            let frac = (p + 1) as f64 / (PHASES + 1) as f64;
            let mut raw = [0f64; 2 * SIDE];
            for (j, tap) in raw.iter_mut().enumerate() {
                // Sample j sits at j − (SIDE − 1) from the earlier neighbour.
                let x = j as f64 - (SIDE as f64 - 1.0) - frac;
                let pi_x = std::f64::consts::PI * x;
                let sinc = if x == 0.0 { 1.0 } else { pi_x.sin() / pi_x };
                let r = x / SIDE as f64;
                *tap = sinc * bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(BETA);
            }
            let sum: f64 = raw.iter().sum();
            for (tap, r) in phase.iter_mut().zip(raw) {
                *tap = (r / sum) as f32;
            }
        }
        let channels = usize::from(channels.max(1));
        Self {
            channels,
            ceiling: ceiling * 10f32.powf(-HEADROOM_DB / 20.0),
            lookahead,
            release: 1.0 - (-1.0 / (RELEASE * rate)).exp(),
            taps,
            history: vec![[0.0; 4 * SIDE]; channels],
            at: 2 * SIDE - 1,
            gain_bound: taps
                .iter()
                .map(|p| p.iter().map(|t| t.abs()).sum::<f32>())
                .fold(0.0, f32::max),
            delayed: VecDeque::new(),
            least: VecDeque::new(),
            recent: VecDeque::new(),
            sum: 0.0,
            held: 1.0,
            seen: 0,
            last_between: 0.0,
            needs: VecDeque::new(),
        }
    }
}

impl Limiter {
    /// Limits `len` samples a channel of planar `input`, appending what comes out, planar, to
    /// `out`: as many as go in, once the look-ahead has filled, delayed by it.
    pub fn push(&mut self, input: &[f32], len: usize, out: &mut Vec<f32>) {
        let mut frames = Vec::new();
        for i in 0..len {
            let frame: Vec<f32> = (0..self.channels)
                .map(|c| input.get(c * len + i).copied().unwrap_or(0.0))
                .collect();
            if let Some(done) = self.step(&frame) {
                frames.push(done);
            }
        }
        planar(&frames, self.channels, out);
    }

    /// Hands out the samples still held, as [`push`](Limiter::push) does, after silence fed
    /// through the look-ahead.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let mut frames = Vec::new();
        let silence = vec![0.0; self.channels];
        for _ in 0..(SIDE + self.lookahead - 1) {
            if let Some(done) = self.step(&silence) {
                frames.push(done);
            }
        }
        planar(&frames, self.channels, out);
    }

    /// Takes one frame in, and gives the frame whose gain is now known, if any.
    fn step(&mut self, frame: &[f32]) -> Option<Vec<f32>> {
        let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
        let frame: Vec<f32> = frame.iter().map(|&x| finite(x)).collect();
        let frame = frame.as_slice();
        self.delayed.extend(frame.iter().copied());
        // The largest of the points between the middle two samples of each channel's window.
        let mut between = 0f32;
        let mut middle = 0f32;
        self.at = (self.at + 1) % (2 * SIDE);
        let at = self.at;
        for (c, history) in self.history.iter_mut().enumerate() {
            let x = frame.get(c).copied().unwrap_or(0.0);
            for slot in [at, at + 2 * SIDE] {
                if let Some(s) = history.get_mut(slot) {
                    *s = x;
                }
            }
            let window = history.get(at + 1..at + 1 + 2 * SIDE).unwrap_or_default();
            middle = middle.max(window.get(SIDE - 1).copied().unwrap_or(0.0).abs());
            let largest = window.iter().fold(0f32, |m, v| m.max(v.abs()));
            if largest * self.gain_bound <= self.ceiling {
                // Nothing between can pass the ceiling: the bound stands for the points.
                between = between.max(largest * self.gain_bound);
                continue;
            }
            for phase in &self.taps {
                between = between.max(dot(phase, window).abs());
            }
        }
        // The sample SIDE behind the newest: itself, and the points on either side.
        let before = std::mem::replace(&mut self.last_between, between);
        let peak = middle.max(before).max(between);
        self.seen += 1;
        let need = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        // The first SIDE needs are of the silence before the first sample.
        if self.seen > SIDE as u64 {
            self.needs.push_back(need);
        }
        let index = self.seen;
        while self.least.back().is_some_and(|&(_, n)| n >= need) {
            self.least.pop_back();
        }
        self.least.push_back((index, need));
        while self
            .least
            .front()
            .is_some_and(|&(i, _)| i + self.lookahead as u64 <= index)
        {
            self.least.pop_front();
        }
        let least = f64::from(self.least.front().map_or(1.0, |&(_, n)| n));
        self.held = least.min(self.held + (1.0 - self.held) * self.release);
        self.recent.push_back(self.held);
        self.sum += self.held;
        if self.recent.len() > self.lookahead {
            self.sum -= self.recent.pop_front().unwrap_or(0.0);
        }
        // The sample the average now covers: lookahead − 1 behind the need's sample, which is
        // SIDE behind the newest.
        if self.seen < (SIDE + self.lookahead) as u64 {
            return None;
        }
        // The running sum's rounding can stray past a need far below 1; the sample's own need
        // bounds its gain whatever the sum says.
        let own = self.needs.pop_front().unwrap_or(1.0);
        let gain = ((self.sum / self.recent.len().max(1) as f64).max(0.0) as f32).min(own);
        let out: Vec<f32> = (0..self.channels)
            .map(|_| self.delayed.pop_front().unwrap_or(0.0) * gain)
            .collect();
        Some(out)
    }
}

/// The sum of the products of `taps` and `window`, in eight running sums so it vectorises.
fn dot(taps: &[f32], window: &[f32]) -> f32 {
    let mut sums = [0f32; 8];
    for (t, w) in taps
        .as_chunks::<8>()
        .0
        .iter()
        .zip(window.as_chunks::<8>().0)
    {
        for ((s, a), b) in sums.iter_mut().zip(t).zip(w) {
            *s += a * b;
        }
    }
    sums.iter().sum()
}

/// The modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..40 {
        let half = x / (2.0 * f64::from(k));
        term *= half * half;
        sum += term;
    }
    sum
}

/// Frames as planar samples, appended to `out`.
fn planar(frames: &[Vec<f32>], channels: usize, out: &mut Vec<f32>) {
    for c in 0..channels {
        out.extend(frames.iter().map(|f| f.get(c).copied().unwrap_or(0.0)));
    }
}

#[cfg(test)]
mod tests;
