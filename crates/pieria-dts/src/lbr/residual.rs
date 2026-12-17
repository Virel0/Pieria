//! The residual part (9.6.3), as far as measured: white noise substituted for the time samples of
//! subbands 2 to 9 of the first channel pair, scaled by grid 1 (table 9-29), and its subband
//! samples turned into lines of the tonal part's spectra by 8-point MDCTs (9.6.4). What
//! `docs/observations/dts-lbr.md` records of ffmpeg's decoder settles each step; the other
//! subbands, the grids that refine grid 1 and the time samples aren't decoded yet.

pub(super) mod tables;

use pieria_core::Error;

use super::bits::Lsb;
use super::synthesis::{SPECTRA, Synthesis};
use super::tables::{MAX_LEVEL, amplitude};
use tables::{AVERAGE, CHANGE, DISTANCE, FIRST};

/// Grid 1's bands in a chunk at 48 kHz, and the values of each in a frame.
const BANDS: usize = 9;
const VALUES: usize = 8;
/// The grid 3 averages that follow them, one for each subband from [`AVERAGED`] on.
const AVERAGES: usize = 29;
const AVERAGED: usize = 4;
/// The subbands, and those decoded: 2 to 9 (ffmpeg's decoder puts no noise in 0 and 1).
const SUBBANDS: usize = 32;
const LOW: usize = 2;
const DECODED: usize = 10;
/// Samples of a subband in a frame, and those that share a grid 1 value.
const SAMPLES: usize = 128;
const SPAN: usize = SAMPLES / VALUES;
/// Noise values ffmpeg's decoder draws in each frame: 128 for each of subbands 2 to 31 of both
/// channels of the first pair, the first channel's first.
const DRAWS: usize = 2 * (SUBBANDS - LOW) * SAMPLES;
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

/// The residual part's state from frame to frame.
#[derive(Debug, Clone)]
pub(super) struct Residual {
    /// The noise generator.
    state: u32,
    /// The last 4 samples of each subband in the frame before, which the next frame's first
    /// MDCT takes in.
    tails: [[f32; 4]; SUBBANDS],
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
            tails: [[0.0; 4]; SUBBANDS],
            basis,
        }
    }

    /// Back to the start of a stream: the generator at its seed, no samples held.
    pub(super) fn reset(&mut self) {
        *self = Self::new();
    }

    /// Forgets the samples held, as when the stream's header changes.
    pub(super) fn clear(&mut self) {
        self.tails = [[0.0; 4]; SUBBANDS];
    }

    /// Draws the frame's noise, scales it by `grid` (the first pair's grid 1 chunk) and adds the
    /// subbands' lines to both output channels' spectra. Without a grid 1 chunk the noise is
    /// drawn and left out, so that only the frame before's last samples sound on: there
    /// ffmpeg's decoder adds a floor at most 2.4e-8, which is left out until the residual part
    /// is whole (`docs/decisions/dts-lbr.md`).
    /// `channel_rate` is the scaled bit rate for each full-band channel.
    pub(super) fn frame(
        &mut self,
        grid: Option<&[u8]>,
        channel_rate: u32,
        synthesis: &mut Synthesis,
    ) {
        let mut samples = [[0.0f32; SAMPLES]; DECODED];
        let rate = channel_rate.clamp(LOW_RATE, FULL_RATE) - LOW_RATE;
        let gain = 0.85 + 0.15 * f64::from(rate) / f64::from(FULL_RATE - LOW_RATE);
        let scales = grid.map_or([[0.0; VALUES]; DECODED], |g| {
            scales(&read_grid(g), gain as f32 * NOISE_SCALE)
        });
        for subband in LOW..SUBBANDS {
            let row = samples.get_mut(subband).zip(scales.get(subband));
            match row {
                Some((out, scale)) => {
                    for (i, s) in out.iter_mut().enumerate() {
                        *s = scale.get(i / SPAN).copied().unwrap_or(0.0) * self.draw();
                    }
                }
                None => {
                    for _ in 0..SAMPLES {
                        self.draw();
                    }
                }
            }
        }
        for _ in 0..DRAWS / 2 {
            self.draw();
        }
        for (subband, x) in samples.iter().enumerate().skip(LOW) {
            self.transform(subband, x, synthesis);
        }
    }

    /// The next noise value, in [−1, 1).
    fn draw(&mut self) -> f32 {
        self.state = self.state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
        self.state.cast_signed() as f32 / 2_147_483_648.0
    }

    /// The 8-point MDCTs of subband `subband`'s samples, one every 4 samples from 4 before the
    /// frame on, added to lines 4 · subband to 4 · subband + 3 of the frame's spectra.
    fn transform(&mut self, subband: usize, x: &[f32; SAMPLES], synthesis: &mut Synthesis) {
        let Some(tail) = self.tails.get_mut(subband) else {
            return;
        };
        let mut run = [0.0f32; SAMPLES + 4];
        let (head, rest) = run.split_at_mut(4);
        head.copy_from_slice(tail);
        rest.copy_from_slice(x);
        if let Some(last) = x.last_chunk::<4>() {
            *tail = *last;
        }
        for (spectrum, block) in run.windows(8).step_by(4).take(SPECTRA).enumerate() {
            let mut lines = [0.0f32; 4];
            for (v, row) in block.iter().zip(&self.basis) {
                for (line, b) in lines.iter_mut().zip(row) {
                    *line += v * b;
                }
            }
            synthesis.add_lines(spectrum, 4 * subband, &lines);
        }
    }
}

/// Grid 1 as read: each band's 8 values, then the grid 3 averages less 16.
struct Grid {
    bands: [[i32; VALUES]; BANDS],
    averages: [i32; AVERAGES],
}

/// Reads a grid 1 chunk (table 9-29). Where it breaks off, on running out or on a distance past
/// a band's eighth value, the values read stay and the rest are 0.
fn read_grid(data: &[u8]) -> Grid {
    let mut grid = Grid {
        bands: [[0; VALUES]; BANDS],
        averages: [0; AVERAGES],
    };
    let _ = read_into(&mut Lsb::new(data), &mut grid);
    grid
}

/// [`read_grid`]'s reading. Each band has a first value, then pairs of a distance and a change
/// until its eighth value, the values between taking their share of the change, truncated.
fn read_into(r: &mut Lsb<'_>, grid: &mut Grid) -> Result<(), Error> {
    let broken = Error::Invalid {
        at: 0,
        what: "a DTS LBR grid 1 band past its eighth value",
    };
    for band in &mut grid.bands {
        let mut value = r.code(&FIRST)? as i32;
        if let Some(first) = band.first_mut() {
            *first = value;
        }
        let mut at = 0;
        while at < VALUES - 1 {
            let distance = r.code(&DISTANCE)? as usize + 1;
            let code = r.code(&CHANGE)? as i32;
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
                    *v = value + change * k as i32 / distance as i32;
                }
            }
            value += change;
            at += distance;
        }
    }
    for average in &mut grid.averages {
        *average = r.code(&AVERAGE)? as i32 - 16;
    }
    Ok(())
}

/// The scale of each decoded subband's noise for each grid 1 value, at `scale` for a level's
/// amplitude. Subbands 2 to 6 and 9 take
/// one band each; 7 and 8 lie between bands 3 and 4 and take 85/128 of the nearer's level and
/// 43/128 of the other's, rounded down; each subband from 4 on then loses its grid 3 average.
fn scales(grid: &Grid, scale: f32) -> [[f32; VALUES]; DECODED] {
    let mut out = [[0.0; VALUES]; DECODED];
    let band = |b: usize, t: usize| grid.bands.get(b).and_then(|v| v.get(t)).copied();
    for t in 0..VALUES {
        let (near, far) = (band(3, t).unwrap_or(0), band(4, t).unwrap_or(0));
        let levels = [
            band(0, t),
            band(1, t),
            band(2, t),
            band(2, t),
            Some(near),
            Some((85 * near + 43 * far) >> 7),
            Some((43 * near + 85 * far) >> 7),
            Some(far),
        ];
        for (subband, level) in (LOW..).zip(levels) {
            let average = subband
                .checked_sub(AVERAGED)
                .and_then(|i| grid.averages.get(i))
                .copied()
                .unwrap_or(0);
            let gain = LOW_GAIN.get(subband - LOW).copied().unwrap_or(1.0);
            if let Some(s) = out.get_mut(subband).and_then(|row| row.get_mut(t)) {
                *s = gain * scale * level_amplitude(level.unwrap_or(0) - average);
            }
        }
    }
    out
}

/// A residual level's amplitude: the tonal amplitudes, with level 0 at 2^−2.25 of level 2's,
/// and none below 0 or above the highest tonal level.
fn level_amplitude(level: i32) -> f32 {
    match level {
        0 => (0.593_75 * 2f64.powf(-2.25) / f64::from(1u32 << 25)) as f32,
        1..=MAX_LEVEL => amplitude(level).unwrap_or(0.0),
        _ => 0.0,
    }
}
