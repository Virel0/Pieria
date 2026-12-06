//! Quantizing a granule and channel. The decoder gives value q of a band back as
//! q^(4/3) 2^(e/4), e = global_gain - 210 - (subblock gain) 8 g - (2 or 4)(sf + pretab)
//! (`docs/observations/mp3-scale.md`). Each band's coarsest e whose noise stays under the noise
//! the model allows is found first (its "need"); every need is then raised by one offset, the
//! global gain and scale factors chosen to meet the raised needs, and the offset searched for
//! the lowest that fits the bits the granule is given. A band whose energy is under what it
//! may take is left at zero.

use std::sync::OnceLock;

use super::granule::{Band, Bands, Coded, Slot};
use super::layout;
use super::scalefac;
use crate::spectrum::powers;
use crate::tables::scale::PRETAB;

/// The lowest and highest offsets searched, in steps of 2^(1/4) (1.5 dB of noise).
pub(crate) const LOWEST: i32 = -120;
pub(crate) const HIGHEST: i32 = 160;

/// How much faster than the lowest band's the highest band's offset grows when bits are short.
const TILT: f32 = 1.0;

/// The largest quantized value: 15 and 13 linbits.
const MOST: f32 = 8206.0;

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
fn round(y: f32, th: &[f32; 32]) -> u32 {
    let q = y as u32;
    let t = th.get(q as usize).copied().unwrap_or(th[31]);
    q + u32::from(y - q as f32 >= t)
}

/// What a granule and channel is quantized from.
#[derive(Debug, Clone)]
pub(crate) struct Input {
    /// Lines in the stored order.
    pub(crate) xr: [f32; 576],
    pub(crate) bands: Bands,
    /// MPEG-2 and 2.5's scale factors.
    pub(crate) lsf: bool,
    /// Long bands' edges at the sample rate.
    pub(crate) edges: &'static [u16; 23],
    /// Where region 0 ends with window switching (block types 1 to 3).
    pub(crate) switched: Option<usize>,
}

/// A band's need: the coarsest exponent that keeps its noise allowed, and the finest its values
/// fit at. `None` for a band with no energy.
#[derive(Debug, Clone, Copy)]
struct Need {
    coarsest: i32,
    finest: i32,
    /// Steps by which the band's allowed noise is above the noise `coarsest` was found for:
    /// a band its allowed noise would leave at zero is measured at 9 dB below its energy,
    /// where its values aren't all zero, and moved back up by this.
    shift: f32,
}

/// How far below its energy a band whose allowed noise is above it is measured, dB.
const MEASURED_BELOW: f32 = 9.0;

/// The work of quantizing one granule and channel.
#[derive(Debug, Clone)]
pub(crate) struct Quantizer {
    input: Input,
    /// |x| and |x|^(3/4).
    ax: [f32; 576],
    ax34: [f32; 576],
    needs: Vec<Option<Need>>,
}

impl Quantizer {
    /// Sets up the quantizing of `input`, finding each band's need.
    pub(crate) fn new(input: Input) -> Self {
        let mut q = Self {
            input,
            ax: [0.0; 576],
            ax34: [0.0; 576],
            needs: Vec::new(),
        };
        for ((a, a34), &x) in q.ax.iter_mut().zip(q.ax34.iter_mut()).zip(&q.input.xr) {
            *a = x.abs();
            *a34 = (*a * a.sqrt()).sqrt();
        }
        let needs: Vec<Option<Need>> = q.input.bands.list.iter().map(|b| q.need(b)).collect();
        q.needs = needs;
        q
    }

    /// The noise of `band` quantized at exponent `e`.
    fn noise(&self, band: &Band, e: i32) -> f32 {
        let th = thresholds();
        let pow = powers();
        let inverse = (-0.1875 * e as f32).exp2();
        let step = (0.25 * e as f32).exp2();
        let (Some(ax), Some(ax34)) = (
            self.ax.get(band.start..band.end),
            self.ax34.get(band.start..band.end),
        ) else {
            return 0.0;
        };
        let mut noise = 0.0f32;
        for (&a, &y) in ax.iter().zip(ax34) {
            let q = round(y * inverse, th);
            let r = pow.get(q as usize).copied().unwrap_or(0.0) * step;
            noise += (a - r) * (a - r);
        }
        noise
    }

    /// The band's need, by bisection between the finest exponent its values fit at and the
    /// coarsest the gain can give.
    fn need(&self, band: &Band) -> Option<Need> {
        let (ax, ax34) = (
            self.ax.get(band.start..band.end)?,
            self.ax34.get(band.start..band.end)?,
        );
        let top = ax34.iter().fold(0.0f32, |m, &v| m.max(v));
        if top == 0.0 {
            return None;
        }
        // q = top 2^(-3e/16) at most MOST - 1/2, with three steps to spare for the scale
        // factors' rounding.
        let finest = ((16.0 / 3.0) * (top / (MOST - 0.5)).log2()).ceil() as i32 + 3;
        let below = band.energy * 10f32.powf(-0.1 * MEASURED_BELOW);
        let allowed = band.allowed.min(below);
        let shift = 10.0 * (band.allowed / allowed).log10() / 1.5;
        let fits = |e: i32| self.noise(band, e) <= allowed;
        // A first guess from the noise of fine quantization: each line's error is about
        // uniform over a step of (4/3) q^(1/3) 2^(e/4), so the band's noise is about
        // 0.148 2^(3e/8) times the sum of the square roots of its values.
        let roots: f32 = ax.iter().map(|a| a.sqrt()).sum();
        let guess = (8.0 / 3.0) * (allowed / (0.148 * roots)).log2();
        let start = if guess.is_finite() {
            guess as i32
        } else {
            finest
        };
        let mut lo = start.clamp(finest, 45);
        let coarsest = if fits(lo) {
            // Up in growing steps until it doesn't fit, then bisect.
            let mut step = 1;
            let mut hi = lo;
            while hi < 45 {
                hi = (lo + step).min(45);
                if !fits(hi) {
                    break;
                }
                lo = hi;
                step *= 2;
            }
            bisect(lo, hi, fits)
        } else {
            let mut step = 1;
            let mut hi = lo;
            loop {
                lo = (hi - step).max(finest);
                if fits(lo) || lo == finest {
                    break;
                }
                hi = lo;
                step *= 2;
            }
            if fits(lo) { bisect(lo, hi, fits) } else { lo }
        };
        Some(Need {
            coarsest,
            finest,
            shift,
        })
    }

    /// Quantizes with every need raised by `offset`, and gives the result with its bits counted:
    /// a long block's Huffman regions cut as `cut` says, or at their best.
    pub(crate) fn at(&self, offset: i32, cut: Option<(u8, u8)>) -> Coded {
        let mut coded = Coded {
            block_type: self.input.bands.block_type,
            ..Coded::default()
        };
        // Each band's target exponent, or none where it can be left at zero. Short of bits,
        // the higher bands give way first: the offset grows with the band's frequency.
        let mut all = [None; 39];
        for ((slot, b), n) in all.iter_mut().zip(&self.input.bands.list).zip(&self.needs) {
            let Some(n) = *n else { continue };
            let offset = if offset > 0 {
                offset as f32 * (1.0 + TILT * b.start as f32 / 576.0)
            } else {
                offset as f32
            };
            if b.energy > b.allowed * 10f32.powf(0.15 * offset) {
                *slot = Some((n.coarsest + (offset + n.shift) as i32).max(n.finest));
            }
        }
        let targets = all.get(..self.needs.len()).unwrap_or_default();
        let Some(gain) = self.fit(targets, &mut coded) else {
            return coded;
        };
        coded.global_gain = (gain + 210) as u8;
        self.quantize(targets, &mut coded);
        self.count(&mut coded, cut);
        coded
    }

    /// The largest scale factor a band's slot holds.
    fn most(&self, block_type: u8, slot: Slot) -> i32 {
        let place = match slot {
            Slot::Long(b) if b < 21 => b,
            Slot::Short(b, w) if b < 12 => 3 * b + w,
            _ => return 0,
        };
        i32::from(if self.input.lsf {
            scalefac::lsf_most(block_type, place)
        } else {
            scalefac::mpeg1_most(block_type, place)
        })
    }

    /// Chooses the global gain, scale factors, subblock gains, `scalefac_scale` and `preflag`
    /// for `targets`; gives the global gain less 210, or none if every band is zero.
    fn fit(&self, targets: &[Option<i32>], coded: &mut Coded) -> Option<i32> {
        let top = targets.iter().flatten().copied().max()?;
        // Scale factors only make a band finer than the global gain, so no band may need it
        // coarser than its values fit at.
        let floor = self
            .needs
            .iter()
            .zip(targets)
            .filter(|(_, t)| t.is_some())
            .filter_map(|(n, _)| n.map(|n| n.finest))
            .max()
            .unwrap_or(-210);
        let block = coded.block_type;
        let short = block == 2;
        let bands = || self.input.bands.list.iter().zip(targets);
        // The highest gain from which scale factors in steps of `k` (and subblock gains) bring
        // every band down to its target.
        let reach = |k: i32| -> i32 {
            let sub = if short { 56 } else { 0 };
            bands()
                .filter_map(|(band, t)| t.map(|t| t + sub + k * self.most(block, band.slot)))
                .fold(top, i32::min)
        };
        let scale = reach(2) < top;
        let k = if scale { 4 } else { 2 };
        let gain = reach(k).max(floor).clamp(-210, 45);
        coded.scalefac_scale = scale;
        if short {
            self.subblock_gains(targets, gain, k, coded);
        }
        for (band, t) in bands() {
            let Some(t) = t else { continue };
            let (base, slot) = match band.slot {
                Slot::Long(b) => (gain, coded.long.get_mut(b)),
                Slot::Short(b, w) => {
                    let sub = coded.subblock_gain.get(w).copied().unwrap_or(0);
                    let slot = coded.short.get_mut(b).and_then(|r| r.get_mut(w));
                    (gain - 8 * i32::from(sub), slot)
                }
            };
            let wanted = (base - t + k - 1)
                .div_euclid(k)
                .clamp(0, self.most(block, band.slot));
            if let Some(slot) = slot {
                *slot = wanted as u8;
            }
        }
        if !short && !self.input.lsf {
            // Bands 11 to 20 all at or above PRETAB: send it as the preflag.
            let mut upper = coded.long.iter().zip(&PRETAB).skip(11);
            if upper.all(|(&s, &p)| s >= p) {
                coded.preflag = true;
                for (s, &p) in coded.long.iter_mut().zip(&PRETAB) {
                    *s -= p;
                }
            }
        }
        Some(gain)
    }

    /// Each short window's subblock gain: enough that every band's scale factor reaches its
    /// target, and as much as all of them need, at most 7; but never so much that a band's
    /// values outgrow the largest the codes hold.
    fn subblock_gains(&self, targets: &[Option<i32>], gain: i32, k: i32, coded: &mut Coded) {
        for (w, sub) in coded.subblock_gain.iter_mut().enumerate() {
            let (mut required, mut common, mut most) = (0, i32::MAX, 7);
            let bands = self.input.bands.list.iter().zip(targets).zip(&self.needs);
            for ((band, t), need) in bands {
                let (Slot::Short(_, bw), Some(t), Some(need)) = (band.slot, *t, need) else {
                    continue;
                };
                if bw == w {
                    let down = gain - t;
                    let beyond = down - k * self.most(2, band.slot);
                    required = required.max((beyond + 7).div_euclid(8));
                    common = common.min(down.div_euclid(8));
                    most = most.min((gain - need.finest).div_euclid(8));
                }
            }
            let common = if common == i32::MAX { 0 } else { common };
            *sub = required.max(common).min(most).clamp(0, 7) as u8;
        }
    }

    /// Quantizes every band at the exponent its scale factors give, or to zero.
    fn quantize(&self, targets: &[Option<i32>], coded: &mut Coded) {
        let th = thresholds();
        let gain = i32::from(coded.global_gain) - 210;
        let k = if coded.scalefac_scale { 4 } else { 2 };
        for (band, t) in self.input.bands.list.iter().zip(targets) {
            let (Some(values), Some(ax34), Some(xr)) = (
                coded.values.get_mut(band.start..band.end),
                self.ax34.get(band.start..band.end),
                self.input.xr.get(band.start..band.end),
            ) else {
                continue;
            };
            if t.is_none() {
                values.fill(0);
                continue;
            }
            let e = match band.slot {
                Slot::Long(b) => {
                    let pre = if coded.preflag {
                        PRETAB.get(b).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    gain - k * i32::from(coded.long.get(b).copied().unwrap_or(0) + pre)
                }
                Slot::Short(b, w) => {
                    let sub = i32::from(coded.subblock_gain.get(w).copied().unwrap_or(0));
                    let s = coded
                        .short
                        .get(b)
                        .and_then(|r| r.get(w))
                        .copied()
                        .unwrap_or(0);
                    gain - 8 * sub - k * i32::from(s)
                }
            };
            let inverse = (-0.1875 * e as f32).exp2();
            for ((v, &y), &x) in values.iter_mut().zip(ax34).zip(xr) {
                let q = round(y * inverse, th).min(MOST as u32) as i32;
                *v = if x < 0.0 { -q } else { q };
            }
        }
    }

    /// Counts the scale factor and Huffman bits, and lays out the Huffman regions.
    fn count(&self, coded: &mut Coded, cut: Option<(u8, u8)>) {
        if self.input.lsf {
            scalefac::lsf(coded);
        } else {
            scalefac::mpeg1(coded, 0);
        }
        self.lay_out(coded, cut);
    }

    /// Lays out the Huffman regions of `coded`, cut as `cut` says or at their best.
    pub(crate) fn lay_out(&self, coded: &mut Coded, cut: Option<(u8, u8)>) {
        let part = layout::plan(&coded.values, self.input.edges, self.input.switched, cut);
        coded.big_values = part.big_values;
        coded.count1_end = part.count1_end;
        coded.tables = part.tables;
        coded.region0_count = part.region0_count;
        coded.region1_count = part.region1_count;
        coded.count1_table = part.count1_table;
        coded.part3 = part.bits;
    }

    /// The lowest offset from `from` up whose bits fit `max_bits`, and its result; the highest
    /// searched if none does.
    pub(crate) fn fit_bits(
        &self,
        from: i32,
        max_bits: u32,
        hint: i32,
        cut: Option<(u8, u8)>,
    ) -> (i32, Coded) {
        let fits = |c: &Coded| c.bits() <= max_bits;
        // Grow a bracket around the hint, then bisect it.
        let mut lo = hint.clamp(from, HIGHEST);
        let coded = self.at(lo, cut);
        if fits(&coded) {
            if lo == from {
                return (lo, coded);
            }
            let mut step = 2;
            let mut hi = lo;
            let mut best = coded;
            loop {
                lo = (hi - step).max(from);
                let c = self.at(lo, cut);
                if !fits(&c) {
                    break;
                }
                best = c;
                hi = lo;
                if lo == from {
                    return (lo, best);
                }
                step *= 2;
            }
            return self.bisect(lo, hi, best, max_bits, cut);
        }
        let mut step = 2;
        loop {
            let hi = (lo + step).min(HIGHEST);
            let c = self.at(hi, cut);
            if fits(&c) || hi == HIGHEST {
                return self.bisect(lo, hi, c, max_bits, cut);
            }
            lo = hi;
            step *= 2;
        }
    }

    /// Bisects between `lo` (doesn't fit) and `hi` (fits, as `best`).
    fn bisect(
        &self,
        mut lo: i32,
        mut hi: i32,
        mut best: Coded,
        max_bits: u32,
        cut: Option<(u8, u8)>,
    ) -> (i32, Coded) {
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            let c = self.at(mid, cut);
            if c.bits() <= max_bits {
                hi = mid;
                best = c;
            } else {
                lo = mid;
            }
        }
        (hi, best)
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
