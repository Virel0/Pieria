//! The residual part (9.6.3), as far as measured: the time samples of the first channel pair's
//! subbands 0 and 1 and of its first channel's subbands 2 to 5 and those the second time samples
//! chunk codes, white noise substituted for those of subbands 2 to 31 not coded, both scaled by
//! grid 1 (table 9-29) and, from subband 4 on, grids 2 and 3, the LPC synthesis of subbands 0 to
//! 2, and each channel's subband samples turned into lines of the tonal part's spectra by 8-point
//! MDCTs and the aliasing cancellation of 9.6.4. What `docs/observations/dts-lbr.md` records of
//! ffmpeg's decoder settles each step; grid 1's stereo part isn't decoded yet.

pub(super) mod low;
mod lpc;
pub(super) mod samples;
mod second;
pub(super) mod tables;

use pieria_core::Error;

use super::bits::Clamped;
use super::synthesis::{SPECTRA, Synthesis};
use super::tables::{MAX_LEVEL, amplitude};
use low::LowBands;
use lpc::Lpc;
use samples::{GRID_2, GRIDDED, TimeSamples};
use tables::GRID_2_BAND;
use tables::{AVERAGE, CHANGE, DISTANCE, FIRST, LEVELS};

/// Grid 1's bands in a chunk at 48 kHz, and the values of each in a frame.
const BANDS: usize = 9;
const VALUES: usize = 8;
/// The grid 3 averages that follow them, one for each subband from [`AVERAGED`] on.
const AVERAGES: usize = 29;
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

/// The frames after one whose subband samples don't match ffmpeg's that its samples reach, by
/// the MDCTs' overlap and the synthesis: ffmpeg's output stayed NaN for 2 frames after the last
/// frame its filter gave NaN in.
const REACH: u8 = 2;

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
    /// How many frames from here on still sound a frame whose samples didn't match ffmpeg's.
    unmatched: u8,
    /// The windowed MDCT's basis: `SHORT_WINDOW[n] · cos(π/4 (n + 2.5)(k + ½))`, row n.
    basis: [[f32; 4]; 8],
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
            unmatched: 0,
            basis,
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
    /// Without a grid 1 chunk the samples of subbands 2 and up are left out, so that only the
    /// frame before's last samples sound on: there ffmpeg's decoder adds a floor at most 2.4e-8,
    /// which is left out until the residual part is whole (`docs/decisions/dts-lbr.md`).
    /// `channel_rate` is the scaled bit rate for each full-band channel. Whether every LPC
    /// synthesis gave samples as ffmpeg's decoder does ([`Lpc::run`]).
    pub(super) fn frame(
        &mut self,
        grid: Option<(&[u8], usize)>,
        time: &TimeSamples,
        low: &LowBands,
        channel_rate: u32,
        synthesis: &mut Synthesis,
    ) -> bool {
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
        let samples = match grid {
            Some((data, len)) => scaled(&noise, time, &read_grid(data, len), gain),
            None => [[0.0; SAMPLES]; SUBBANDS],
        };
        let (mut left, mut right) = (samples, samples);
        let mut matching = true;
        if let Some(row) = left.get_mut(LOW) {
            let read = time.count.get(LOW).is_some_and(|&n| n > 0);
            matching = self.lpc.run(row, &[time.lpc], read);
        }
        matching &= self.low_bands(low, &mut left, &mut right);
        self.transform(0, &left, synthesis);
        self.transform(1, &right, synthesis);
        if !matching {
            self.unmatched = REACH;
            return false;
        }
        if self.unmatched > 0 {
            self.unmatched -= 1;
            return false;
        }
        true
    }

    /// Subbands 0 and 1 of both channels: each channel's samples at its levels, a sum and a
    /// difference over 2 where the stereo byte says, then each channel's LPC synthesis. Whether
    /// each synthesis gave samples as ffmpeg's decoder does.
    fn low_bands(&mut self, low: &LowBands, left: &mut Subbands, right: &mut Subbands) -> bool {
        let mut matching = true;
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
                matching &= lpc.run(row, sets, count > 0);
            }
            let [l, r] = rows;
            if let (Some(a), Some(b)) = (left.get_mut(subband), right.get_mut(subband)) {
                (*a, *b) = (l, r);
            }
        }
        matching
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
                let Some(lines) = spectrum.get_mut(4 * subband..4 * subband + 4) else {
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
            for (subband, four) in lines.as_chunks::<4>().0.iter().enumerate() {
                synthesis.add_lines(channel, s, 4 * subband, four);
            }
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
fn scaled(noise: &Subbands, time: &TimeSamples, grid: &Grid, gain: f32) -> Subbands {
    let mut out = [[0.0; SAMPLES]; SUBBANDS];
    for (subband, row) in out.iter_mut().enumerate().take(SHAPED).skip(LOW) {
        let share = gain * NOISE_SCALE * LOW_GAIN.get(subband - LOW).copied().unwrap_or(1.0);
        for (i, s) in row.iter_mut().enumerate() {
            *s = unscaled(noise, time, subband, i, share);
        }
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
        for (i, s) in row.iter_mut().enumerate() {
            let weight = if cut {
                1.0
            } else {
                shape.get(i).copied().unwrap_or(0.0)
            };
            *s = unscaled(noise, time, subband, i, gain * NOISE_SCALE * weight);
        }
    }
    for (subband, row) in out.iter_mut().enumerate().skip(LOW) {
        for (i, s) in row.iter_mut().enumerate() {
            *s *= level_amplitude(level(grid, time, subband, i));
        }
    }
    out
}

/// Sample `i` of subband `subband` before its level: its time sample times their scale where
/// coded, else its noise value times `scale`.
fn unscaled(noise: &Subbands, time: &TimeSamples, subband: usize, i: usize, scale: f32) -> f32 {
    let at = |rows: &Subbands| rows.get(subband).and_then(|r| r.get(i)).copied();
    let coded = time.count.get(subband).is_some_and(|&n| i < n);
    if coded {
        at(&time.values).unwrap_or(0.0) * samples::SCALE
    } else {
        at(noise).unwrap_or(0.0) * scale
    }
}

/// The level of sample `i` of subband `subband`: grid 1's for its 16 samples, less grid 2's
/// value for its 2 samples from subband 4 on (its band as [`GRID_2_BAND`] says), less its grid 3
/// value (less 16) for its 16 samples, all modulo 256.
fn level(grid: &Grid, time: &TimeSamples, subband: usize, i: usize) -> u8 {
    let mut level = grid.level(subband, i / SPAN);
    if subband >= GRIDDED {
        let values = match GRID_2_BAND.get(subband).copied().unwrap_or(0) {
            0 => Some(&time.grid_2),
            band => time.grid_2_high.get(band - 1),
        };
        let g2 = values.and_then(|b| b.get(i * GRID_2 / SAMPLES));
        level = level.wrapping_sub(g2.copied().unwrap_or(0));
    }
    let g3 = time.grid_3.get(subband).and_then(|row| row.get(i / SPAN));
    level.wrapping_sub(g3.copied().unwrap_or(0))
}

/// Grid 1 as read: each band's 8 values, then the grid 3 averages less 16, all kept as bytes
/// (modulo 256), as ffmpeg's decoder keeps them.
struct Grid {
    bands: [[u8; VALUES]; BANDS],
    averages: [u8; AVERAGES],
}

impl Grid {
    /// The level of subband `subband` at grid 1 value `t`: its band's value, or between two
    /// bands' values [`LEVELS`] weighs, less its grid 3 average from subband 4 on, modulo 256.
    fn level(&self, subband: usize, t: usize) -> u8 {
        let value = |b: u8| -> u32 {
            let v = self.bands.get(usize::from(b)).and_then(|v| v.get(t));
            u32::from(v.copied().unwrap_or(0))
        };
        let Some(&(a, b, w)) = subband.checked_sub(LOW).and_then(|i| LEVELS.get(i)) else {
            return 0;
        };
        let w = u32::from(w);
        let level = ((128 - w) * value(a) + w * value(b)) >> 7;
        let average = subband
            .checked_sub(AVERAGED)
            .and_then(|i| self.averages.get(i))
            .copied()
            .unwrap_or(0);
        (level as u8).wrapping_sub(average)
    }
}

/// Reads a grid 1 chunk (table 9-29) of `len` bytes, the first of `data`, as ffmpeg's decoder
/// does (`docs/observations/dts-lbr.md`). Its bands' reading stops where fewer than [`NEEDED`]
/// bits are left before a value, or at a distance past a band's eighth value: the values read
/// stay and the rest, the averages included, are 0. The averages are read to the end, on into
/// the bytes after the chunk as [`Clamped`] reads them.
fn read_grid(data: &[u8], len: usize) -> Grid {
    let mut grid = Grid {
        bands: [[0; VALUES]; BANDS],
        averages: [0; AVERAGES],
    };
    let _ = read_into(&mut Clamped::new(data, len), &mut grid);
    grid
}

/// [`read_grid`]'s reading: each band as [`read_band`] reads it, then the averages.
fn read_into(r: &mut Clamped<'_>, grid: &mut Grid) -> Result<(), Error> {
    for band in &mut grid.bands {
        read_band(r, band)?;
    }
    for average in &mut grid.averages {
        *average = (r.code(&AVERAGE)? as u8).wrapping_sub(16);
    }
    Ok(())
}

/// Reads a band of scale factors (table 9-29) into `band`: a first value, then pairs of a
/// distance and a change until its eighth value, the values between taking their share of the
/// change, truncated. Each code is read only while [`NEEDED`] bits or more are left; a distance
/// past the eighth value is an error, the values read so far kept.
fn read_band(r: &mut Clamped<'_>, band: &mut [u8; VALUES]) -> Result<(), Error> {
    let broken = Error::Invalid {
        at: 0,
        what: "a DTS LBR grid 1 band past its eighth value",
    };
    let short = Error::Truncated { at: 0 };
    let value_of = |r: &mut Clamped<'_>, table: &[(u8, u8)]| {
        if r.left() < NEEDED {
            return Err(short.clone());
        }
        r.code(table)
    };
    let mut value = value_of(r, &FIRST)? as i32;
    if let Some(first) = band.first_mut() {
        *first = value as u8;
    }
    let mut at = 0;
    while at < VALUES - 1 {
        let distance = value_of(r, &DISTANCE)? as usize + 1;
        let code = value_of(r, &CHANGE)? as i32;
        let change = if code & 1 == 1 {
            (code + 1) / 2
        } else {
            -(code / 2)
        };
        if at + distance >= VALUES {
            return Err(broken);
        }
        for k in 1..=distance {
            if let Some(v) = band.get_mut(at + k) {
                *v = (value + change * k as i32 / distance as i32) as u8;
            }
        }
        value += change;
        at += distance;
    }
    Ok(())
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
