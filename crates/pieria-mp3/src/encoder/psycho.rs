//! The psychoacoustic model: how much noise each scale factor band can take unheard, from the
//! granule's own transform lines. It is this encoder's own, from general hearing science rather
//! than any standard's model: each band's energy spreads to its neighbours on the Bark scale
//! (steeply downwards, gently upwards), the spread energy less an offset that is larger for tonal
//! bands than for noisy ones gives the mask, and the threshold in quiet is its floor.

use std::sync::OnceLock;

use crate::tables::scale::{LONG_EDGES, SHORT_WIDTHS};

/// Long blocks' bands.
pub(crate) const LONG: usize = 22;
/// Short blocks' bands, in each window.
pub(crate) const SHORT: usize = 13;

/// Masking spread to bands above the masker, dB per Bark.
const UPWARD: f64 = -15.0;
/// Masking spread to bands below the masker, dB per Bark.
const DOWNWARD: f64 = -27.0;
/// The mask's offset below the spread energy for noise, dB.
const NOISE_OFFSET: f64 = 6.0;
/// The flatness of noise's lines, dB below 0, from which tonality is counted.
const NOISE_FLATNESS: f32 = 5.0;
/// Below this Bark, the noise offset grows to `LOW_OFFSET` at 0.
const LOW_BARK: f64 = 12.0;
const LOW_OFFSET: f64 = 24.0;
/// For a tone, the offset is this plus the band's Bark.
const TONE_OFFSET: f64 = 14.5;
/// The power of the lines per Bark the masks are weighted by.
const DENSITY_POWER: f64 = 1.0;
/// The level a full-scale sine is taken to play at, dB SPL, to place the threshold in quiet.
const FULL_SCALE_SPL: f64 = 96.0;
/// The transform lines' energy for a full-scale sine, per granule: 1.19 measured for a 1 kHz
/// sine through `transform::analyse` and `transform::mdct`.
const FULL_SCALE_ENERGY: f64 = 1.19;

/// A block kind's bands at one sample rate.
#[derive(Debug, Clone)]
pub(crate) struct BandSet<const N: usize> {
    /// Each band's lines within one window (0 to 576 long, 0 to 192 short).
    pub(crate) ranges: [(usize, usize); N],
    /// Each band's threshold in quiet, as line energy.
    quiet: [f32; N],
    /// spread[b][j]: how much of band j's energy masks band b.
    spread: [[f32; N]; N],
    /// Each band's centre on the Bark scale.
    bark: [f32; N],
    /// What each band's mask is scaled by: its lines per Bark against the densest band's, to
    /// a power, which makes narrow bands keep less noise, as a critical band's worth of noise
    /// costs fewer bits there.
    weight: [f32; N],
}

/// The bands of both block kinds at one sample rate.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    pub(crate) long: BandSet<LONG>,
    pub(crate) short: BandSet<SHORT>,
}

/// The model at a sample rate, by its place in the tables.
pub(crate) fn model(rate_table: usize) -> &'static Model {
    static MODELS: OnceLock<[Model; 9]> = OnceLock::new();
    let models = MODELS.get_or_init(|| std::array::from_fn(Model::new));
    models.get(rate_table).unwrap_or(&models[0])
}

/// The sample rate of each place in the tables.
const RATES: [f64; 9] = [
    44100.0, 48000.0, 32000.0, 22050.0, 24000.0, 16000.0, 11025.0, 12000.0, 8000.0,
];

/// Bark from hertz (Zwicker and Terhardt's approximation).
fn bark(f: f64) -> f64 {
    13.0 * (0.00076 * f).atan() + 3.5 * (f / 7500.0).powi(2).atan()
}

/// The threshold in quiet in dB SPL (Terhardt's approximation), held at its 16 kHz value above.
fn quiet_db(f: f64) -> f64 {
    let k = (f.max(20.0) / 1000.0).min(16.0);
    3.64 * k.powf(-0.8) - 6.5 * (-0.6 * (k - 3.3).powi(2)).exp() + 1e-3 * k.powi(4)
}

impl<const N: usize> BandSet<N> {
    fn new(ranges: [(usize, usize); N], lines: usize, rate: f64) -> Self {
        let hz = |line: f64| line * rate / 2.0 / lines as f64;
        let mut bark_of = [0.0f32; N];
        let mut quiet = [0.0f32; N];
        for ((&(lo, hi), b), q) in ranges.iter().zip(&mut bark_of).zip(&mut quiet) {
            *b = bark(hz((lo + hi) as f64 / 2.0)) as f32;
            // The quietest line of the band, as a sine's energy in the lines.
            let db = (lo..hi.max(lo + 1))
                .map(|l| quiet_db(hz(l as f64 + 0.5)))
                .fold(f64::MAX, f64::min);
            // A short window's lines carry a third of a granule's energy.
            let scale = FULL_SCALE_ENERGY * lines as f64 / 576.0;
            *q = (scale * 10f64.powf((db - FULL_SCALE_SPL) / 10.0)) as f32;
        }
        // Each row is scaled to sum to one, so that a spectrum of equal band energies spreads to
        // the same energies, and a lone masker's own band is held lower by what its neighbours
        // would have added.
        let mut spread = [[0.0f32; N]; N];
        for (row, &zb) in spread.iter_mut().zip(&bark_of) {
            let mut sum = 0.0f64;
            for (s, &zj) in row.iter_mut().zip(&bark_of) {
                let dz = f64::from(zb - zj);
                let db = if dz >= 0.0 {
                    UPWARD * dz
                } else {
                    -DOWNWARD * dz
                };
                let w = 10f64.powf(db / 10.0);
                *s = w as f32;
                sum += w;
            }
            for s in row.iter_mut() {
                *s = (f64::from(*s) / sum) as f32;
            }
        }
        let mut density = [0.0f64; N];
        for (d, &(lo, hi)) in density.iter_mut().zip(&ranges) {
            let width = bark(hz(hi as f64)) - bark(hz(lo as f64));
            *d = (hi - lo) as f64 / width.max(1e-3);
        }
        let densest = density.iter().copied().fold(1e-9, f64::max);
        let weight = density.map(|d| (d / densest).powf(DENSITY_POWER) as f32);
        Self {
            ranges,
            quiet,
            spread,
            bark: bark_of,
            weight,
        }
    }

    /// Each band's energy and the noise it can take, from the lines of one window: `lines(l)` is
    /// its line `l` in frequency order.
    pub(crate) fn thresholds(
        &self,
        lines: impl Fn(usize) -> f32,
        energy: &mut [f32; N],
        allowed: &mut [f32; N],
    ) {
        let mut tonal = [0.0f32; N];
        for ((&(lo, hi), e), t) in self.ranges.iter().zip(energy.iter_mut()).zip(&mut tonal) {
            let (mut sum, mut logs) = (0.0f32, 0.0f32);
            for l in lo..hi {
                let v = lines(l);
                let p = v * v;
                sum += p;
                logs += (p + 1e-20).ln();
            }
            *e = sum;
            let n = (hi - lo).max(1) as f32;
            // Spectral flatness: about -5 dB for noise, whose transform lines are single
            // Gaussian values, and far below for a tone. -30 dB counts as fully tonal.
            let flat = if sum > 0.0 {
                10.0 * ((logs / n).exp() / (sum / n + 1e-20)).log10()
            } else {
                0.0
            };
            *t = ((-flat - NOISE_FLATNESS) / (30.0 - NOISE_FLATNESS)).clamp(0.0, 1.0);
        }
        for (((((a, row), &t), &z), &q), &w) in allowed
            .iter_mut()
            .zip(&self.spread)
            .zip(&tonal)
            .zip(&self.bark)
            .zip(&self.quiet)
            .zip(&self.weight)
        {
            let spread: f32 = row.iter().zip(energy.iter()).map(|(s, e)| s * e).sum();
            let z = f64::from(z);
            let noise = NOISE_OFFSET + (LOW_OFFSET - NOISE_OFFSET) * (1.0 - z / LOW_BARK).max(0.0);
            let offset = f64::from(t) * (TONE_OFFSET + z) + f64::from(1.0 - t) * noise;
            *a = (spread * w * 10f64.powf(-offset / 10.0) as f32).max(q);
        }
    }
}

impl Model {
    fn new(rate_table: usize) -> Self {
        let rate = RATES.get(rate_table).copied().unwrap_or(44100.0);
        let edges = LONG_EDGES.get(rate_table).unwrap_or(&LONG_EDGES[0]);
        let mut long = [(0usize, 0usize); LONG];
        for (r, pair) in long.iter_mut().zip(edges.windows(2)) {
            if let [lo, hi] = *pair {
                *r = (usize::from(lo), usize::from(hi));
            }
        }
        let widths = SHORT_WIDTHS.get(rate_table).unwrap_or(&SHORT_WIDTHS[0]);
        let mut short = [(0usize, 0usize); SHORT];
        let mut at = 0usize;
        for (r, &w) in short.iter_mut().zip(widths) {
            *r = (at, at + usize::from(w));
            at += usize::from(w);
        }
        Self {
            long: BandSet::new(long, 576, rate),
            short: BandSet::new(short, 192, rate),
        }
    }
}

#[cfg(test)]
mod tests;
