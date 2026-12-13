//! The psychoacoustic model: how much noise each scale factor band can take unheard, from the
//! frame's own transform lines. It began as `pieria-mp3`'s encoder's model
//! (`docs/decisions/mp3-encoder.md`), laid over AAC's bands: each band's energy spreads to its
//! neighbours on the Bark scale (steeply downwards, gently upwards), the spread energy less an
//! offset that is larger for tonal bands than for noisy ones gives the mask, and the threshold in
//! quiet is its floor. Its offsets are AAC's own, measured (`docs/decisions/aac-encoder.md`).

use std::sync::OnceLock;

use crate::tables;

/// The most bands a rate has, long or short.
pub(crate) const MAX_BANDS: usize = 52;

/// Masking spread to bands above the masker, dB per Bark.
const UPWARD: f64 = -15.0;
/// Masking spread to bands below the masker, dB per Bark.
const DOWNWARD: f64 = -27.0;
/// The mask's offset below the spread energy for noise, dB.
const NOISE_OFFSET: f64 = 3.0;
/// The flatness of noise's lines, dB below 0, from which tonality is counted.
const NOISE_FLATNESS: f32 = 5.0;
/// Below this Bark, the noise offset grows to `LOW_OFFSET` at 0.
const LOW_BARK: f64 = 12.0;
const LOW_OFFSET: f64 = 18.0;
/// The offset for a tone, dB, at every Bark.
const TONE_OFFSET: f64 = 14.0;
/// Where the threshold in quiet stops rising, kHz: at 21 dB SPL. Risen to 66 dB SPL by 16 kHz,
/// it left the bands above 12 kHz out of most frames, holes in cymbals and breath.
const QUIET_HELD_FROM: f64 = 12.0;
/// The level a full-scale sine is taken to play at, dB SPL, to place the threshold in quiet.
const FULL_SCALE_SPL: f64 = 96.0;
/// The lines' energy for a full-scale sine in a long frame: 1, as the transform's lines are
/// X / 512 (`mdct.rs`); a short window's lines hold 1/64 of it.
const FULL_SCALE_LONG: f64 = 1.0;
const FULL_SCALE_SHORT: f64 = 1.0 / 64.0;

/// A block kind's bands at one sample rate.
#[derive(Debug, Clone)]
pub(crate) struct BandSet {
    /// Each band's lines within one window (0 to 1024 long, 0 to 128 short).
    pub(crate) ranges: Vec<(usize, usize)>,
    /// Each band's threshold in quiet, as line energy.
    quiet: Vec<f32>,
    /// spread[b][j]: how much of band j's energy masks band b.
    spread: Vec<Vec<f32>>,
    /// Each band's centre on the Bark scale.
    bark: Vec<f32>,
    /// What each band's mask is scaled by: its lines per Bark against the densest band's,
    /// which makes narrow bands keep less noise, as a critical band's worth of noise costs fewer
    /// bits there.
    /// At low bit rates a power under 1 of it (`Settings::weight_power`).
    weight: Vec<f32>,
}

/// The bands of both block kinds at one sample rate.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    pub(crate) long: BandSet,
    pub(crate) short: BandSet,
    /// The sample rate, hertz.
    pub(crate) rate: f64,
    /// The bands a TNS filter can reach in a long and in a short window
    /// (`docs/observations/aac-tables.md`, "Where a filter reaches").
    pub(crate) tns_reach: (usize, usize),
}

/// The sample rate of each rate index.
pub(crate) const RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// The model at rate index `index`.
pub(crate) fn model(index: usize) -> &'static Model {
    static MODELS: OnceLock<[Model; 13]> = OnceLock::new();
    let models = MODELS.get_or_init(|| std::array::from_fn(Model::new));
    models.get(index).unwrap_or(&models[4])
}

/// Bark from hertz (Zwicker and Terhardt's approximation).
pub(crate) fn bark(f: f64) -> f64 {
    13.0 * (0.00076 * f).atan() + 3.5 * (f / 7500.0).powi(2).atan()
}

/// The threshold in quiet in dB SPL (Terhardt's approximation), held at its value at
/// [`QUIET_HELD_FROM`] above.
fn quiet_db(f: f64) -> f64 {
    let k = (f.max(20.0) / 1000.0).min(QUIET_HELD_FROM);
    3.64 * k.powf(-0.8) - 6.5 * (-0.6 * (k - 3.3).powi(2)).exp() + 1e-3 * k.powi(4)
}

/// A band set's ranges from band edges.
fn ranges(edges: &[u16]) -> Vec<(usize, usize)> {
    edges
        .windows(2)
        .filter_map(|p| match *p {
            [lo, hi] => Some((usize::from(lo), usize::from(hi))),
            _ => None,
        })
        .collect()
}

impl BandSet {
    fn new(ranges: Vec<(usize, usize)>, lines: usize, rate: f64, full_scale: f64) -> Self {
        let hz = |line: f64| line * rate / 2.0 / lines as f64;
        let bark_of: Vec<f32> = ranges
            .iter()
            .map(|&(lo, hi)| bark(hz((lo + hi) as f64 / 2.0)) as f32)
            .collect();
        // The quietest line of each band, as a sine's energy in the lines.
        let quiet = ranges
            .iter()
            .map(|&(lo, hi)| {
                let db = (lo..hi.max(lo + 1))
                    .map(|l| quiet_db(hz(l as f64 + 0.5)))
                    .fold(f64::MAX, f64::min);
                (full_scale * 10f64.powf((db - FULL_SCALE_SPL) / 10.0)) as f32
            })
            .collect();
        // Each row scaled to sum to one, so that a spectrum of equal band energies spreads to the
        // same energies.
        let spread = bark_of
            .iter()
            .map(|&zb| {
                let row: Vec<f64> = bark_of
                    .iter()
                    .map(|&zj| {
                        let dz = f64::from(zb - zj);
                        let db = if dz >= 0.0 {
                            UPWARD * dz
                        } else {
                            -DOWNWARD * dz
                        };
                        10f64.powf(db / 10.0)
                    })
                    .collect();
                let sum: f64 = row.iter().sum();
                row.iter().map(|w| (w / sum) as f32).collect()
            })
            .collect();
        let density: Vec<f64> = ranges
            .iter()
            .map(|&(lo, hi)| {
                (hi - lo) as f64 / (bark(hz(hi as f64)) - bark(hz(lo as f64))).max(1e-3)
            })
            .collect();
        let densest = density.iter().copied().fold(1e-9, f64::max);
        let weight = density.iter().map(|d| (d / densest) as f32).collect();
        Self {
            ranges,
            quiet,
            spread,
            bark: bark_of,
            weight,
        }
    }

    /// Each band's energy and the noise it can take, from the lines of one window: `lines` holds
    /// them in frequency order.
    #[cfg(test)]
    pub(crate) fn thresholds(&self, lines: &[f32], energy: &mut [f32], allowed: &mut [f32]) {
        let mut tonal = [0.0f32; MAX_BANDS];
        self.measure(lines, energy, allowed, &mut tonal, 1.0);
    }

    /// As [`BandSet::thresholds`], each band's mask scaled by its weight to the power `power`
    /// rather than by its weight and the noise offset's rise below Bark 12 by `power` of it, and
    /// each band's tonality into `tonal`: 0 for noise, 1 for a tone, from its lines' spectral
    /// flatness.
    pub(crate) fn measure(
        &self,
        lines: &[f32],
        energy: &mut [f32],
        allowed: &mut [f32],
        tonal: &mut [f32],
        power: f32,
    ) {
        for ((&(lo, hi), e), t) in self
            .ranges
            .iter()
            .zip(energy.iter_mut())
            .zip(tonal.iter_mut())
        {
            let (mut sum, mut logs) = (0.0f32, 0.0f32);
            for &v in lines.get(lo..hi).unwrap_or_default() {
                let p = v * v;
                sum += p;
                logs += (p + 1e-20).ln();
            }
            *e = sum;
            let n = (hi - lo).max(1) as f32;
            // Spectral flatness: about -5 dB for noise and far below for a tone; -30 dB counts as
            // fully tonal.
            let flat = if sum > 0.0 {
                10.0 * ((logs / n).exp() / (sum / n + 1e-20)).log10()
            } else {
                0.0
            };
            *t = ((-flat - NOISE_FLATNESS) / (30.0 - NOISE_FLATNESS)).clamp(0.0, 1.0);
        }
        let bands = self.ranges.len();
        let energy = energy.get(..bands).unwrap_or_default();
        for (b, a) in allowed.iter_mut().enumerate().take(bands) {
            let row = self.spread.get(b).map_or(&[][..], Vec::as_slice);
            let spread: f32 = row.iter().zip(energy).map(|(s, e)| s * e).sum();
            let z = f64::from(self.bark.get(b).copied().unwrap_or(0.0));
            let t = f64::from(tonal.get(b).copied().unwrap_or(0.0));
            // The extra offset low down takes the same power as the weight.
            let low = (LOW_OFFSET - NOISE_OFFSET) * f64::from(power);
            let noise = NOISE_OFFSET + low * (1.0 - z / LOW_BARK).max(0.0);
            let offset = t * TONE_OFFSET + (1.0 - t) * noise;
            let w = self.weight.get(b).copied().unwrap_or(1.0).powf(power);
            let q = self.quiet.get(b).copied().unwrap_or(0.0);
            *a = (spread * w * 10f64.powf(-offset / 10.0) as f32).max(q);
        }
    }
}

impl Model {
    fn new(index: usize) -> Self {
        let rate = f64::from(RATES.get(index).copied().unwrap_or(44100));
        let long = tables::LONG
            .get(index)
            .copied()
            .flatten()
            .unwrap_or_default();
        let short = tables::SHORT
            .get(index)
            .copied()
            .flatten()
            .unwrap_or_default();
        let reach = |table: &[u8; 13]| usize::from(table.get(index).copied().unwrap_or(0));
        Self {
            long: BandSet::new(ranges(long), 1024, rate, FULL_SCALE_LONG),
            short: BandSet::new(ranges(short), 128, rate, FULL_SCALE_SHORT),
            rate,
            tns_reach: (reach(&tables::TNS_LONG), reach(&tables::TNS_SHORT)),
        }
    }
}

#[cfg(test)]
mod tests;
