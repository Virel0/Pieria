//! The residual part (9.6.3), as far as measured: the time samples of the first channel pair's
//! subbands 0 and 1 and of its first channel's subbands 2 to 5 and those the second time samples
//! chunk codes, white noise substituted for those of subbands 2 to 31 not coded, both scaled by
//! grid 1 (table 9-29) and, from subband 4 on, grids 2 and 3, the LPC synthesis of subbands 0 to
//! 2, and each channel's subband samples turned into lines of the tonal part's spectra by 8-point
//! MDCTs and the aliasing cancellation of 9.6.4, each channel's samples first taking grid 1's
//! stereo gains. What `docs/observations/dts-lbr.md` records of ffmpeg's decoder settles each
//! step.

mod grid;
pub(super) mod low;
mod lpc;
pub(super) mod samples;
mod second;
mod stereo;
pub(super) mod tables;

use super::synthesis::{SPECTRA, Synthesis};
use super::tables::{MAX_LEVEL, amplitude};
use grid::{Grid, read_grid};
use low::LowBands;
#[cfg(test)]
pub(in crate::lbr) use lpc::drift_of;
use lpc::{Lpc, Prepared};
use samples::{GRID_2, GRIDDED, TimeSamples};
use stereo::{GROUPS, Stereo};
use tables::GRID_2_BAND;

/// Grid 1's bands in a chunk at 48 kHz, and the values of each in a frame.
const BANDS: usize = 9;
const VALUES: usize = 8;
/// The grid 3 averages that follow them, one for each subband from [`AVERAGED`] on: ffmpeg's
/// decoder reads 28, where table 9-23 has 29, the stereo part coming right after them.
const AVERAGES: usize = 28;
const AVERAGED: usize = 4;
/// The subbands, and the first with noise (ffmpeg's decoder puts none in 0 and 1).
const SUBBANDS: usize = 32;
const LOW: usize = 2;
/// The output channels: the embedded stereo downmix's left and right.
const CHANNELS: usize = 2;
/// Samples of a subband in a frame, and those that share a grid 1 value.
const SAMPLES: usize = 128;
const SPAN: usize = SAMPLES / VALUES;
/// Noise values ffmpeg's decoder draws in each frame for the first pair's second channel, after
/// those for each sample of subbands 2 to 31 of the first channel that isn't coded.
const SECOND_DRAWS: usize = (SUBBANDS - LOW) * SAMPLES;
/// The noise generator: state · `MULTIPLIER` + `INCREMENT` modulo 2^32, from state 1 when the
/// decoder starts; each value is the new state as a signed 32-bit number over 2^31.
const MULTIPLIER: u32 = 1_103_515_245;
const INCREMENT: u32 = 12_345;
/// The noise's scale at a grid level's amplitude, as measured, and its share in subbands 2 to 4.
/// The scale falls linearly to 0.85 of it as the bit rate for each full-band channel falls from
/// 32,000 to 14,000.
const NOISE_SCALE: f32 = 0.277_539_44;
const FULL_RATE: u32 = 32_000;
const LOW_RATE: u32 = 14_000;
const LOW_GAIN: [f32; 3] = [0.25, 0.5, 0.75];
/// From subband [`SHAPED`] on, a sample is the noise value times the scale, `HIGH_GAIN` and
/// (1 + `SHAPE` · Σ |the same sample of subbands 2 to 5 before its level| / `SHAPE_UNIT`), the
/// sample before its level being a noise value times its share of the scale, or a time sample's
/// value times its own scale.
const SHAPED: usize = 10;
const SHAPE_UNIT: f32 = NOISE_SCALE / 4.0;
const HIGH_GAIN: f32 = 0.5;
const SHAPE: f32 = 0.098_125;
/// 9.6.4's aliasing cancellation, between subbands i and i + 1 for i from [`ALIASED`] on.
const ALIASED: usize = 12;
const AL1: f32 = 0.308_658_28;
const AL2: f32 = 0.038_060_234;
/// ffmpeg's decoder reads a grid 1 band's value only with this many bits or more left in the
/// chunk; with fewer it stops reading the chunk.
const NEEDED: usize = 20;
/// Table 9-34's short window, for the 8-point MDCT of each subband.
const SHORT_WINDOW: [f64; 8] = [
    0.022_810_892_882_56,
    0.417_997_730_233_26,
    0.908_448_070_898_85,
    0.999_739_797_730_34,
    0.999_739_797_730_34,
    0.908_448_070_898_85,
    0.417_997_730_233_26,
    0.022_810_892_882_56,
];

/// The frames after one whose subband samples differ from ffmpeg's that its samples reach, by
/// the MDCTs' overlap and the synthesis: ffmpeg's output stayed NaN for 2 frames after the last
/// frame its filter gave NaN in.
const REACH: usize = 2;

/// A frame's samples of each subband.
type Subbands = [[f32; SAMPLES]; SUBBANDS];

/// The residual part's state from frame to frame.
#[derive(Debug, Clone)]
pub(super) struct Residual {
    /// The noise generator.
    state: u32,
    /// The last 4 samples of each subband of each channel in the frame before, which the next
    /// frame's first MDCT takes in.
    tails: [[[f32; 4]; SUBBANDS]; CHANNELS],
    /// Subband 2's LPC synthesis in the first channel.
    lpc: Lpc,
    /// The LPC synthesis of subbands 0 and 1 in each channel.
    low_lpc: [[Lpc; CHANNELS]; LOW],
    /// How far ffmpeg's decoder's subband samples may be from this frame's and from those of
    /// each frame before that still sounds, the latest first.
    spreads: [f64; REACH + 1],
    /// Grid 1's stereo gains.
    stereo: Stereo,
    /// The windowed MDCT's basis: `SHORT_WINDOW[n] · cos(π/4 (n + 2.5)(k + ½))`, row n.
    basis: [[f32; 4]; 8],
    /// [`level_amplitude`] of each level.
    amplitudes: [f32; 256],
}

impl Residual {
    /// The state at the start of a stream.
    pub(super) fn new() -> Self {
        let mut basis = [[0.0; 4]; 8];
        for (n, (row, w)) in basis.iter_mut().zip(SHORT_WINDOW).enumerate() {
            for (k, b) in row.iter_mut().enumerate() {
                let x = std::f64::consts::FRAC_PI_4 * (n as f64 + 2.5) * (k as f64 + 0.5);
                *b = (w * x.cos()) as f32;
            }
        }
        Self {
            state: 1,
            tails: [[[0.0; 4]; SUBBANDS]; CHANNELS],
            lpc: Lpc::default(),
            low_lpc: Default::default(),
            spreads: [0.0; REACH + 1],
            stereo: Stereo::new(),
            basis,
            amplitudes: std::array::from_fn(|level| level_amplitude(level as u8)),
        }
    }

    /// Back to the start of a stream: the generator at its seed, no samples held.
    pub(super) fn reset(&mut self) {
        *self = Self::new();
    }

    /// Forgets the samples held, as when the stream's header changes.
    pub(super) fn clear(&mut self) {
        self.tails = [[[0.0; 4]; SUBBANDS]; CHANNELS];
        self.lpc = self.lpc.cleared();
        for lpc in self.low_lpc.iter_mut().flatten() {
            *lpc = lpc.cleared();
        }
    }

    /// Takes the frame's time samples, draws noise for the samples not coded, scales both by
    /// `grid` (the first pair's grid 1 chunk: the bytes from its start to the end of the frame
    /// chunk, and its length) and grids 2 and 3, runs subband 2's LPC synthesis, adds subbands
    /// 0 and 1 from `low`, and adds the subbands' lines to both output channels' spectra.
    /// Without a grid 1 chunk the noise takes every level 0, as ffmpeg's decoder's floor does
    /// (at most 2.4e-8), and the frame no time samples.
    /// Each channel's samples take grid 1's stereo gains. `channel_rate` is the scaled bit rate
    /// for each full-band channel. How far ffmpeg's decoder's subband samples may be from those
    /// sounding in this frame: the most, over this frame and the [`REACH`] before, of each
    /// frame's LPC syntheses' sum ([`Lpc::run`]); infinite where a stereo gain wasn't measured.
    pub(super) fn frame(
        &mut self,
        grid: Option<(&[u8], usize)>,
        time: &TimeSamples,
        low: &LowBands,
        channel_rate: u32,
        synthesis: &mut Synthesis,
    ) -> f64 {
        // A channel of subbands 0 and 1 cut short draws for the samples not read, which aren't
        // heard; one not read at all draws none.
        for &count in low.count.iter().flatten() {
            if count > 0 {
                for _ in count..SAMPLES {
                    self.draw();
                }
            }
        }
        // Subbands whose samples were read in part draw for the rest as they are read; then
        // each subband not coded draws for all its samples, in order.
        let mut noise = [[0.0f32; SAMPLES]; SUBBANDS];
        for &subband in time.cut.iter().flatten() {
            let (Some(row), Some(&count)) = (noise.get_mut(subband), time.count.get(subband))
            else {
                continue;
            };
            for v in row.iter_mut().skip(count) {
                *v = self.draw();
            }
        }
        for (row, &count) in noise.iter_mut().zip(&time.count).skip(LOW) {
            if count == 0 {
                for v in row.iter_mut() {
                    *v = self.draw();
                }
            }
        }
        for _ in 0..SECOND_DRAWS {
            self.draw();
        }
        let rate = channel_rate.clamp(LOW_RATE, FULL_RATE) - LOW_RATE;
        let gain = (0.85 + 0.15 * f64::from(rate) / f64::from(FULL_RATE - LOW_RATE)) as f32;
        let grid = grid.map(|(data, len)| read_grid(data, len));
        let silent = &Grid::silent();
        let samples = scaled(
            &noise,
            time,
            grid.as_ref().unwrap_or(silent),
            gain,
            &self.amplitudes,
        );
        let (mut left, mut right) = (samples, samples);
        let stereo = grid.as_ref().and_then(|g| g.stereo.as_ref());
        let mut spread = 0.0f64;
        for (channel, rows) in [&mut left, &mut right].into_iter().enumerate() {
            let mut gains = [[0.0; SAMPLES]; GROUPS];
            if !self.stereo.gains(stereo, channel, &mut gains) {
                spread = f64::INFINITY;
            }
            // Where the stereo part applies, the right channel's samples change sign in each 16
            // samples whose bit of the subband's stereo byte is set.
            let flipping = channel == 1 && stereo.is_some_and(|s| s.applies);
            let rows = rows.iter_mut().zip(&time.stereo).skip(LOW);
            for ((row, &flips), g) in rows.zip(gains.iter().flat_map(|g| [g; 4])) {
                let flips = if flipping { flips } else { 0 };
                for (i, (s, g)) in row.iter_mut().zip(g).enumerate() {
                    *s *= if flips >> (i / SPAN) & 1 == 1 { -g } else { *g };
                }
            }
        }
        self.stereo.next(stereo);
        let sets = low.lpc.iter().flatten().flatten().chain([&time.lpc]);
        let prepared = Prepared::of(sets.flatten().copied());
        if let Some(row) = left.get_mut(LOW) {
            let read = time.count.get(LOW).is_some_and(|&n| n > 0);
            spread += self.lpc.run_prepared(row, &[time.lpc], read, &prepared);
        }
        spread += self.low_bands(low, &prepared, &mut left, &mut right);
        self.transform(0, &left, synthesis);
        self.transform(1, &right, synthesis);
        self.spreads.rotate_right(1);
        if let Some(first) = self.spreads.first_mut() {
            *first = spread;
        }
        self.spreads.iter().fold(0.0, |w, &s| w.max(s))
    }

    /// Subbands 0 and 1 of both channels: each channel's samples at its levels, a sum and a
    /// difference over 2 where the stereo byte says, then each channel's LPC synthesis. The sum
    /// of how far each synthesis may be from ffmpeg's decoder's ([`Lpc::run`]).
    fn low_bands(
        &mut self,
        low: &LowBands,
        prepared: &Prepared,
        left: &mut Subbands,
        right: &mut Subbands,
    ) -> f64 {
        let mut spread = 0.0;
        for subband in 0..LOW {
            let mut rows = [[0.0f32; SAMPLES]; CHANNELS];
            for (channel, row) in rows.iter_mut().enumerate() {
                let at = |i: usize| -> Option<(f32, u8)> {
                    let v = low.values.get(subband)?.get(channel)?.get(i)?;
                    let level = low.levels.get(subband)?.get(channel)?.get(i / SPAN)?;
                    Some((*v, *level))
                };
                let count = low.count.get(subband).and_then(|c| c.get(channel));
                for (i, s) in row.iter_mut().enumerate().take(count.copied().unwrap_or(0)) {
                    if let Some((v, level)) = at(i) {
                        *s = v * samples::SCALE * level_amplitude(level);
                    }
                }
            }
            let stereo = low.stereo.get(subband).copied().unwrap_or(0);
            let [l, r] = &mut rows;
            for (i, (a, b)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                if stereo >> (i / SPAN) & 1 == 1 {
                    (*a, *b) = ((*a + *b) / 2.0, (*a - *b) / 2.0);
                }
            }
            for (channel, row) in rows.iter_mut().enumerate() {
                let (Some(lpc), Some(sets), Some(&count)) = (
                    self.low_lpc
                        .get_mut(subband)
                        .and_then(|l| l.get_mut(channel)),
                    low.lpc.get(subband).and_then(|l| l.get(channel)),
                    low.count.get(subband).and_then(|c| c.get(channel)),
                ) else {
                    continue;
                };
                spread += lpc.run_prepared(row, sets, count > 0, prepared);
            }
            let [l, r] = rows;
            if let (Some(a), Some(b)) = (left.get_mut(subband), right.get_mut(subband)) {
                (*a, *b) = (l, r);
            }
        }
        spread
    }

    /// The next noise value, in [−1, 1).
    fn draw(&mut self) -> f32 {
        self.state = self.state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
        self.state.cast_signed() as f32 / 2_147_483_648.0
    }

    /// The 8-point MDCTs of each subband's samples, one every 4 samples from 4 before the frame
    /// on, give lines 4 · subband to 4 · subband + 3 of the frame's spectra; neighbouring
    /// subbands from [`ALIASED`] on then exchange their touching lines, and the lines are added
    /// to channel `channel`'s.
    fn transform(&mut self, channel: usize, samples: &Subbands, synthesis: &mut Synthesis) {
        let mut spectra = [[0.0f32; SUBBANDS * 4]; SPECTRA];
        let Some(tails) = self.tails.get_mut(channel) else {
            return;
        };
        for (subband, (x, tail)) in samples.iter().zip(tails).enumerate() {
            let mut run = [0.0f32; SAMPLES + 4];
            let (head, rest) = run.split_at_mut(4);
            head.copy_from_slice(tail);
            rest.copy_from_slice(x);
            if let Some(last) = x.last_chunk::<4>() {
                *tail = *last;
            }
            for (spectrum, block) in spectra.iter_mut().zip(run.windows(8).step_by(4)) {
                let Some(lines) = spectrum.as_chunks_mut::<4>().0.get_mut(subband) else {
                    continue;
                };
                for (v, row) in block.iter().zip(&self.basis) {
                    for (line, b) in lines.iter_mut().zip(row) {
                        *line += v * b;
                    }
                }
            }
        }
        for (s, lines) in spectra.iter_mut().enumerate() {
            for i in ALIASED..SUBBANDS - 1 {
                cancel(lines, 4 * i + 3, AL1);
                cancel(lines, 4 * i + 2, AL2);
            }
            synthesis.add_spectrum(channel, s, lines);
        }
    }
}

/// 9.6.4's butterfly with weight `al` between line `low` of a subband and the line of the next
/// subband as far above that subband's first line as `low` is below its own last. The
/// specification adds both products to the upper line; ffmpeg's decoder subtracts them, as
/// measured.
fn cancel(lines: &mut [f32], low: usize, al: f32) {
    let high = low + 2 * (4 - low % 4) - 1;
    let (Some(&x), Some(&y)) = (lines.get(low), lines.get(high)) else {
        return;
    };
    let (a, b) = (x * al, y * al);
    if let Some(v) = lines.get_mut(low) {
        *v = x + b - a;
    }
    if let Some(v) = lines.get_mut(high) {
        *v = y - b - a;
    }
}

/// Each subband's samples: its time samples where coded, else its noise values, scaled by its
/// level's amplitude for each sample, at `gain`, the noise scale's share for the bit rate.
/// `amplitudes` holds [`level_amplitude`] of every level.
fn scaled(
    noise: &Subbands,
    time: &TimeSamples,
    grid: &Grid,
    gain: f32,
    amplitudes: &[f32; 256],
) -> Subbands {
    let mut out = [[0.0; SAMPLES]; SUBBANDS];
    for (subband, row) in out.iter_mut().enumerate().take(SHAPED).skip(LOW) {
        let share = gain * NOISE_SCALE * LOW_GAIN.get(subband - LOW).copied().unwrap_or(1.0);
        unscaled(row, noise, time, subband, |_| share);
    }
    let mut shape = [0.0f32; SAMPLES];
    for (i, s) in shape.iter_mut().enumerate() {
        let sum: f32 = (LOW..LOW + 4)
            .filter_map(|k| out.get(k).and_then(|row| row.get(i)))
            .map(|v| v.abs())
            .sum();
        *s = HIGH_GAIN * (1.0 + SHAPE * sum / SHAPE_UNIT);
    }
    for (subband, row) in out.iter_mut().enumerate().skip(SHAPED) {
        // The rest of a subband whose samples were read in part is noise at the full scale,
        // without the shape.
        let cut = time.count.get(subband).is_some_and(|&n| n > 0);
        unscaled(row, noise, time, subband, |i| {
            let weight = if cut {
                1.0
            } else {
                shape.get(i).copied().unwrap_or(0.0)
            };
            gain * NOISE_SCALE * weight
        });
    }
    for (subband, row) in out.iter_mut().enumerate().skip(LOW) {
        for (s, level) in row.iter_mut().zip(levels(grid, time, subband)) {
            *s *= amplitudes.get(usize::from(level)).copied().unwrap_or(0.0);
        }
    }
    out
}

/// Subband `subband`'s samples before their levels into `row`: its time samples times their
/// scale where coded, else its noise values times `scale` of the sample's place.
fn unscaled(
    row: &mut [f32; SAMPLES],
    noise: &Subbands,
    time: &TimeSamples,
    subband: usize,
    scale: impl Fn(usize) -> f32,
) {
    let count = time.count.get(subband).copied().unwrap_or(0);
    let (Some(values), Some(noise)) = (time.values.get(subband), noise.get(subband)) else {
        return;
    };
    for (i, ((s, v), n)) in row.iter_mut().zip(values).zip(noise).enumerate() {
        *s = if i < count {
            v * samples::SCALE
        } else {
            n * scale(i)
        };
    }
}

/// The level of each sample of subband `subband`: grid 1's for its 16 samples, less grid 2's
/// value for its 2 samples from subband 4 on (its band as [`GRID_2_BAND`] says), less its grid 3
/// value (less 16) for its 16 samples, all modulo 256.
fn levels(grid: &Grid, time: &TimeSamples, subband: usize) -> [u8; SAMPLES] {
    let grid_2 = match GRID_2_BAND.get(subband).copied().unwrap_or(0) {
        _ if subband < GRIDDED => None,
        0 => Some(&time.grid_2),
        band => time.grid_2_high.get(band - 1),
    };
    let grid_3 = time.grid_3.get(subband);
    let mut out = [0u8; SAMPLES];
    for (t, span) in out.as_chunks_mut::<SPAN>().0.iter_mut().enumerate() {
        let g3 = grid_3.and_then(|row| row.get(t)).copied().unwrap_or(0);
        let level = grid.level(subband, t);
        for (j, l) in span.iter_mut().enumerate() {
            let i = t * SPAN + j;
            let g2 = grid_2.and_then(|b| b.get(i * GRID_2 / SAMPLES));
            *l = level
                .wrapping_sub(g2.copied().unwrap_or(0))
                .wrapping_sub(g3);
        }
    }
    out
}

/// A residual level's amplitude: the tonal amplitudes, with level 0 at 2^−2.25 of level 2's,
/// and none above the highest tonal level.
fn level_amplitude(level: u8) -> f32 {
    match i32::from(level) {
        0 => (0.593_75 * 2f64.powf(-2.25) / f64::from(1u32 << 25)) as f32,
        q @ 1..=MAX_LEVEL => amplitude(q).unwrap_or(0.0),
        _ => 0.0,
    }
}
