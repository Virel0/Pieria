//! A channel's quantized values to its spectrum: the |q|^(4/3) law and the scale factors' gain
//! (`docs/observations/aac-tables.md`, "Reading lines back out of decoded audio"), and the noise
//! of noise bands (`docs/observations/aac-decoding.md`).

use std::sync::OnceLock;

use crate::ics::{Channel, MAX_BANDS, NOISE, Rate};
use crate::tables;

/// The largest quantized magnitude: an escape's 8191 with a pulse's 15 on it.
const MAX_QUANTIZED: usize = 8191 + 15;

/// |q|^(4/3) for every magnitude.
pub(crate) fn powers() -> &'static [f32] {
    static POWERS: OnceLock<Vec<f32>> = OnceLock::new();
    POWERS.get_or_init(|| {
        (0..=MAX_QUANTIZED)
            .map(|q| (q as f64).powf(4.0 / 3.0) as f32)
            .collect()
    })
}

/// 2^((sf - 200) / 4) for every scale factor a band can have, 0 to 255.
fn gains() -> &'static [f32; 256] {
    static GAINS: OnceLock<[f32; 256]> = OnceLock::new();
    GAINS.get_or_init(|| std::array::from_fn(|sf| power(sf as i32)))
}

/// 2^((sf - 200) / 4).
fn power(sf: i32) -> f32 {
    2f64.powf(f64::from(sf - tables::UNIT_SCALE_FACTOR) / 4.0) as f32
}

/// The gain of scale factor `sf`: 2^((sf - 200) / 4), eight times that in short windows.
fn gain(sf: i32, short: bool) -> f32 {
    let g = usize::try_from(sf)
        .ok()
        .and_then(|i| gains().get(i).copied())
        .unwrap_or_else(|| power(sf));
    if short { g * tables::SHORT_GAIN } else { g }
}

/// A random number generator for noise bands: Marsaglia's 32-bit xorshift. Noise is random by
/// nature, and only its energy is measured: the two decoders differ from each other there, and
/// Pieria from both (`docs/observations/aac-decoding.md`).
#[derive(Debug, Clone)]
pub(crate) struct Noise(u32);

impl Default for Noise {
    fn default() -> Self {
        Self(1)
    }
}

impl Noise {
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as i32) as f32
    }
}

impl Channel {
    /// Turns the quantized values into the spectrum, and fills noise bands; intensity bands stay
    /// at zero for the channel pair to fill.
    pub(crate) fn dequantize(&mut self, rate: &Rate, noise: &mut Noise) {
        self.dequantize_inlined(rate, noise);
    }

    /// [`Channel::dequantize`] inlined into its caller, for `crate::simd`'s copy for AVX2.
    #[inline(always)]
    pub(crate) fn dequantize_inlined(&mut self, rate: &Rate, noise: &mut Noise) {
        let info = self.info;
        let short = info.short();
        let edges = info.bands(rate);
        let stride = if short { 128 } else { 0 };
        let powers = powers();
        self.spectrum = [0.0; 1024];
        let mut window = 0;
        for g in 0..info.group_count {
            let size = usize::from(info.groups.get(g).copied().unwrap_or(0));
            let books = self.books.get(g).copied().unwrap_or([0; MAX_BANDS]);
            let values = self.values.get(g).copied().unwrap_or([0; MAX_BANDS]);
            for (band, (&book, &value)) in books.iter().zip(&values).enumerate().take(info.max_sfb)
            {
                let (Some(&lo), Some(&hi)) = (edges.get(band), edges.get(band + 1)) else {
                    continue;
                };
                // Worked out once for the group's windows, and only for books with values.
                let g = if (1..=11).contains(&book) {
                    gain(value, short)
                } else {
                    0.0
                };
                for w in window..window + size {
                    let range = w * stride + usize::from(lo)..w * stride + usize::from(hi);
                    let (Some(out), Some(q)) = (
                        self.spectrum.get_mut(range.clone()),
                        self.quantized.get(range),
                    ) else {
                        continue;
                    };
                    match book {
                        1..=11 => {
                            for (o, &q) in out.iter_mut().zip(q) {
                                let p = powers.get(q.unsigned_abs() as usize).copied();
                                *o = p.unwrap_or(0.0).copysign(q as f32) * g;
                            }
                        }
                        NOISE => fill_noise(out, value, short, noise),
                        _ => {}
                    }
                }
            }
            window += size;
        }
    }
}

/// Fills one window's band with noise of energy 2^((energy - 190) / 2), 64 times that in short
/// windows: the sum of the squares of its lines.
fn fill_noise(out: &mut [f32], energy: i32, short: bool, noise: &mut Noise) {
    let mut sum = 0.0f64;
    for o in out.iter_mut() {
        *o = noise.next();
        sum += f64::from(*o) * f64::from(*o);
    }
    let target = 2f64.powf(f64::from(energy - 190) / 2.0) * if short { 64.0 } else { 1.0 };
    let scale = if sum > 0.0 {
        (target / sum).sqrt()
    } else {
        0.0
    };
    for o in out.iter_mut() {
        *o = (f64::from(*o) * scale) as f32;
    }
}
