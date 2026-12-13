//! Quantizing a frame and channel. The decoder gives value q of a band with scale factor sf back
//! as q^(4/3) 2^(e/4), e = sf - 200 (`docs/observations/aac-tables.md`, "The quantizer"). As in
//! `pieria-mp3`'s encoder, each band's coarsest e whose noise stays under the noise the model
//! allows is found first (its "need"); every need is then raised by one offset, and the frame's
//! offset searched for the lowest that fits its bits. The offset counts quarter steps, each band
//! rounding it at its own place among four, so that a quarter step moves a quarter of the bands
//! and the bits a frame takes can come close to what it is given. A band whose energy is under what it may
//! take is left at zero. Scale factors run from band to band in steps of at most 60, and from 0
//! to 255; where needs are further apart, the finer band is made coarser.

use std::sync::OnceLock;

use super::analysis::{Analysed, Band};
use super::codes::MOST;
use super::noise;
use crate::spectrum::powers;
use crate::tables::UNIT_SCALE_FACTOR;

/// The lowest and highest offsets searched, in quarters of a step of 2^(1/4) (1.5 dB of noise).
pub(crate) const LOWEST: i32 = -480;
pub(crate) const HIGHEST: i32 = 640;

/// Quarters of a step in a step.
pub(crate) const QUARTERS: i32 = 4;

/// The finest and coarsest exponents scale factors 0 to 255 give.
const FINEST: i32 = -UNIT_SCALE_FACTOR;
const COARSEST: i32 = 255 - UNIT_SCALE_FACTOR;

/// The largest step between one coded band's scale factor and the next's.
const STEP: i32 = 60;

/// How much faster than the lowest band's the highest band's offset grows when bits are short.
const TILT: f32 = 0.5;

/// How far below its energy a band whose allowed noise is above it is measured, dB.
const MEASURED_BELOW: f32 = 9.0;

/// Where q's rounding goes up: the q + 1 whose reconstruction is nearer, for small q.
fn thresholds() -> &'static [f32; 32] {
    static TABLE: OnceLock<[f32; 32]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|q| {
            let a = (q as f64).powf(4.0 / 3.0);
            let b = (q as f64 + 1.0).powf(4.0 / 3.0);
            (((a + b) / 2.0).powf(0.75) - q as f64) as f32
        })
    })
}

/// Quantizes y (|x|^(3/4) over the step's) to the value whose reconstruction is nearest x.
#[inline(always)]
fn round(y: f32, th: &[f32; 32]) -> i32 {
    let q = y as u32;
    let t = th.get(q as usize).copied().unwrap_or(th[31]);
    (q + u32::from(y - q as f32 >= t)) as i32
}

/// A band's need: the coarsest exponent that keeps its noise allowed, and the finest its values
/// fit at.
#[derive(Debug, Clone, Copy)]
struct Need {
    coarsest: i32,
    finest: i32,
    /// Steps by which the band's allowed noise is above the noise `coarsest` was found for: a
    /// band its allowed noise would leave at zero is measured at 9 dB below its energy, where
    /// its values aren't all zero, and moved back up by this.
    shift: f32,
}

/// A frame and channel quantized: its values in the coded order and each band's exponent, none
/// where the band is all zeros.
#[derive(Debug, Clone)]
pub(crate) struct Quantized {
    pub(crate) values: [i32; 1024],
    pub(crate) exponents: Vec<Option<i32>>,
    /// Each band's largest magnitude.
    pub(crate) most: Vec<i32>,
}

/// The work of quantizing one frame and channel.
#[derive(Debug, Clone)]
pub(crate) struct Quantizer {
    pub(crate) analysed: Analysed,
    /// |x|^(3/4).
    ax34: [f32; 1024],
    needs: Vec<Option<Need>>,
}

impl Quantizer {
    /// Sets up the quantizing of `analysed`, finding each band's need.
    pub(crate) fn new(analysed: Analysed) -> Self {
        let mut q = Self {
            analysed,
            ax34: [0.0; 1024],
            needs: Vec::new(),
        };
        for (a34, &x) in q.ax34.iter_mut().zip(&q.analysed.xr) {
            let a = x.abs();
            *a34 = (a * a.sqrt()).sqrt();
        }
        q.needs = q.analysed.bands.iter().map(|b| q.need(b)).collect();
        q
    }

    /// The noise of `band` quantized at exponent `e`.
    fn noise(&self, band: &Band, e: i32) -> f32 {
        let th = thresholds();
        let pow = powers();
        let inverse = (-0.1875 * e as f32).exp2();
        let step = (0.25 * e as f32).exp2();
        let (Some(xr), Some(ax34)) = (
            self.analysed.xr.get(band.start..band.end),
            self.ax34.get(band.start..band.end),
        ) else {
            return 0.0;
        };
        let mut noise = 0.0f32;
        for (&x, &y) in xr.iter().zip(ax34) {
            let q = round(y * inverse, th);
            let r = pow.get(q as usize).copied().unwrap_or(0.0) * step;
            let a = x.abs();
            noise += (a - r) * (a - r);
        }
        noise
    }

    /// The band's need, by bisection between the finest exponent its values fit at and the
    /// coarsest a scale factor gives.
    fn need(&self, band: &Band) -> Option<Need> {
        let ax34 = self.ax34.get(band.start..band.end)?;
        let top = ax34.iter().fold(0.0f32, |m, &v| m.max(v));
        if top == 0.0 {
            return None;
        }
        // q = top 2^(-3e/16) at most MOST - 1/2.
        let finest = (((16.0 / 3.0) * (top / (MOST as f32 - 0.5)).log2()).ceil() as i32)
            .clamp(FINEST, COARSEST);
        let below = band.energy * 10f32.powf(-0.1 * MEASURED_BELOW);
        let allowed = band.allowed.min(below);
        let shift = 10.0 * (band.allowed / allowed).log10() / 1.5;
        let fits = |e: i32| self.noise(band, e) <= allowed;
        // A first guess from the noise of fine quantization: each line's error is about uniform
        // over a step of (4/3) q^(1/3) 2^(e/4), so the band's noise is about 0.148 2^(3e/8)
        // times the sum of the square roots of its values.
        let xr = self.analysed.xr.get(band.start..band.end)?;
        let roots: f32 = xr.iter().map(|a| a.abs().sqrt()).sum();
        let guess = (8.0 / 3.0) * (allowed / (0.148 * roots)).log2();
        let start = if guess.is_finite() {
            guess as i32
        } else {
            finest
        };
        let lo = start.clamp(finest, COARSEST);
        let coarsest = if fits(lo) {
            climb(lo, fits)
        } else {
            descend(lo, finest, fits)
        };
        Some(Need {
            coarsest,
            finest,
            shift,
        })
    }

    /// Quantizes with every need raised by `offset` quarter steps, without noise bands.
    #[cfg(test)]
    pub(crate) fn at(&self, offset: i32, out: &mut Quantized) {
        self.at_with(offset, out, &mut Vec::new(), None);
    }

    /// Quantizes with every need raised by `offset` quarter steps; puts the noise energy of each
    /// band sent as noise in `noise` (`noise.rs`), its values left at zero. The second channel of
    /// a pair follows the first's choice, `lead` (its noise and the mid/side flags), in the bands
    /// coded as mid and side: noise in both or in neither.
    pub(crate) fn at_with(
        &self,
        offset: i32,
        out: &mut Quantized,
        noise: &mut Vec<Option<i32>>,
        lead: Option<(&[Option<i32>], &[bool])>,
    ) {
        let bands = &self.analysed.bands;
        out.exponents.clear();
        noise.clear();
        let steps = offset as f32 / QUARTERS as f32;
        // Short of bits, the higher bands give way first: the offset grows with frequency.
        for (i, (b, n)) in bands.iter().zip(&self.needs).enumerate() {
            let raised = if steps > 0.0 {
                steps * (1.0 + TILT * b.place)
            } else {
                steps
            };
            let led = lead.and_then(|(n, flags)| {
                let flag = flags.get(i).copied().unwrap_or(false);
                flag.then(|| n.get(i).copied().flatten().is_some())
            });
            let substitute = match led {
                Some(follow) => follow,
                None => noise::substitute(b, raised),
            };
            if substitute {
                noise.push(Some(noise::level(b.own)));
                out.exponents.push(None);
                continue;
            }
            noise.push(None);
            let target = n.and_then(|n| {
                let place = (i % QUARTERS as usize) as f32 / QUARTERS as f32;
                (b.energy > b.allowed * 10f32.powf(0.15 * raised))
                    .then(|| (n.coarsest + (raised + n.shift + place).floor() as i32).max(n.finest))
            });
            out.exponents.push(target.map(|e| e.min(COARSEST)));
        }
        out.values = [0; 1024];
        out.most.clear();
        out.most.resize(bands.len(), 0);
        // Bands that come out all zeros lose their scale factor, which can leave the steps
        // between the others too large again; after a few tries, the last keeps them, coded as
        // zeros with their scale factor.
        for last in [false, false, false, true] {
            settle(&mut out.exponents);
            if !self.quantize(out, !last) {
                break;
            }
        }
    }

    /// Quantizes every band at its exponent, or to zero; where `drop`, marks bands that come out
    /// all zeros as having no exponent; gives whether any came out all zeros with one.
    fn quantize(&self, out: &mut Quantized, drop: bool) -> bool {
        let th = thresholds();
        let mut zeroed = false;
        let bands = self.analysed.bands.iter();
        for ((band, e), most) in bands.zip(out.exponents.iter_mut()).zip(out.most.iter_mut()) {
            let (Some(values), Some(ax34), Some(xr)) = (
                out.values.get_mut(band.start..band.end),
                self.ax34.get(band.start..band.end),
                self.analysed.xr.get(band.start..band.end),
            ) else {
                continue;
            };
            let Some(exponent) = *e else {
                values.fill(0);
                *most = 0;
                continue;
            };
            let inverse = (-0.1875 * exponent as f32).exp2();
            let mut top = 0;
            for ((v, &y), &x) in values.iter_mut().zip(ax34).zip(xr) {
                let q = round(y * inverse, th).min(MOST);
                top = top.max(q);
                *v = if x < 0.0 { -q } else { q };
            }
            *most = top;
            if top == 0 {
                zeroed = true;
                if drop {
                    *e = None;
                }
            }
        }
        zeroed
    }
}

/// Keeps the exponents of the bands that have one within [`STEP`] of each other in order: a band
/// far finer than the one before is made coarser, then one far finer than the one after.
fn settle(exponents: &mut [Option<i32>]) {
    let mut before: Option<i32> = None;
    for e in exponents.iter_mut().flatten() {
        if let Some(b) = before {
            *e = (*e).max(b - STEP);
        }
        before = Some(*e);
    }
    let mut after: Option<i32> = None;
    for e in exponents.iter_mut().rev().flatten() {
        if let Some(a) = after {
            *e = (*e).max(a - STEP);
        }
        after = Some(*e);
    }
}

/// The largest exponent from `lo` (which fits) up to the coarsest that fits, by growing steps
/// then bisection.
fn climb(mut lo: i32, fits: impl Fn(i32) -> bool) -> i32 {
    let mut step = 1;
    let mut hi = lo;
    while hi < COARSEST {
        hi = (lo + step).min(COARSEST);
        if !fits(hi) {
            return bisect(lo, hi, fits);
        }
        lo = hi;
        step *= 2;
    }
    lo
}

/// The largest exponent below `hi` (which doesn't fit) and down to `finest` that fits, or
/// `finest` if none does.
fn descend(mut hi: i32, finest: i32, fits: impl Fn(i32) -> bool) -> i32 {
    let mut step = 1;
    loop {
        let lo = (hi - step).max(finest);
        if fits(lo) {
            return bisect(lo, hi, fits);
        }
        if lo == finest {
            return finest;
        }
        hi = lo;
        step *= 2;
    }
}

/// The largest exponent from `lo` (which fits) below `hi` (which doesn't) that fits.
fn bisect(mut lo: i32, mut hi: i32, fits: impl Fn(i32) -> bool) -> i32 {
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

#[cfg(test)]
mod tests;
