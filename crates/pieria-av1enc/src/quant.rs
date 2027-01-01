//! Quantization: the encoder's choice of levels for transform coefficients, and the
//! dequantization of 7.12.3 that the decoder applies to them, with the specification's
//! `Dc_Qlookup` and `Ac_Qlookup` steps and no quantizer matrices.

use std::sync::LazyLock;

use crate::simd::{self, quant::Rule};
use crate::tables::{ac_q, dc_q, places, scan};

/// How far below a half a coefficient may be and still round up: a dead zone, which trades a
/// little distortion for many fewer small levels.
const ROUND_DC: f64 = 0.45;
/// See [`ROUND_DC`], for the other coefficients; [`trim`] drops the levels of ±1 that don't
/// pay for themselves.
const ROUND_AC: f64 = 0.42;

/// The bits a level of ±1 that is not the block's last is taken to cost [`trim`].
const BITS_ONE: f64 = 1.6;
/// The same of one that is, which moves the end of block too.
const BITS_LAST: f64 = 3.5;
/// [`BITS_LAST`] for [`crate::Preset::LIVE`]: of 2 to 20 bits, 9 took the fewest bytes on
/// film at the same VMAF, SSIM and PSNR (`docs/decisions/av1-encoder.md`).
const LIVE_LAST: f64 = 9.0;

/// How much finer than luma [`crate::Preset::LIVE`] codes chroma, in quantizer indices: at
/// luma's own quantizer its chroma fell far behind another encoder's on film, whose blocks
/// mostly had no chroma level at all (`docs/decisions/av1-encoder.md`).
const LIVE_CHROMA: u8 = 25;

/// `DeltaQUDc` and `DeltaQUAc`, which hold for V too, of a frame at `qindex`, for
/// [`crate::Preset::LIVE`] if `live`: chroma's own quantizer index stays 1 or more.
pub(crate) fn chroma_delta(qindex: u8, live: bool) -> i32 {
    match live {
        true => -i32::from(LIVE_CHROMA.min(qindex.saturating_sub(1))),
        false => 0,
    }
}

/// The quantizer steps of one frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quantizer {
    dc: i32,
    ac: i32,
    bit_depth: u8,
    /// The bits a level of ±1 is taken to cost as a block's last.
    last: f64,
}

impl Quantizer {
    /// The steps of `qindex` at `bit_depth`, every plane alike.
    pub(crate) fn new(bit_depth: u8, qindex: u8) -> Self {
        Self {
            dc: dc_q(bit_depth, qindex),
            ac: ac_q(bit_depth, qindex),
            bit_depth,
            last: BITS_LAST,
        }
    }

    /// Luma's and chroma's steps in a frame of [`crate::Preset::LIVE`] at `qindex`.
    pub(crate) fn live(bit_depth: u8, qindex: u8) -> [Self; 2] {
        let chroma = i32::from(qindex) + chroma_delta(qindex, true);
        [qindex, chroma.clamp(0, 255) as u8].map(|q| Self {
            last: LIVE_LAST,
            ..Self::new(bit_depth, q)
        })
    }

    /// The DC step, in the units of the coefficients.
    pub(crate) fn dc(&self) -> i32 {
        self.dc
    }

    /// The AC step, in the units of the coefficients.
    pub(crate) fn ac(&self) -> i32 {
        self.ac
    }

    fn step(&self, position: usize) -> i32 {
        if position == 0 { self.dc } else { self.ac }
    }

    /// The largest level whose dequantized value neither wraps (`& 0xFFFFFF`) nor needs the
    /// clamp of 7.12.3.
    fn most(&self, position: usize, denominator: i32) -> i32 {
        let q = self.step(position).max(1);
        let limit = (1i32 << (7 + self.bit_depth)) - 1;
        (0xFF_FFFF / q).min(limit * denominator / q).min(0xF_FFFF)
    }

    /// Levels for the coefficients `coefficients` of the square transform `4 << tx` wide.
    pub(crate) fn quantize(&self, coefficients: &[f64], tx: usize, levels: &mut [i32]) {
        let denominator = denominator(tx);
        // The step and the largest level of the first coefficient, and of the others.
        let of = |i: usize| {
            let step = f64::from(self.step(i)) / f64::from(denominator);
            (step, self.most(i, denominator))
        };
        let (first, others) = (of(0), of(1));
        for (i, (&x, level)) in coefficients.iter().zip(levels.iter_mut()).enumerate() {
            let ((step, most), round) = if i == 0 {
                (first, ROUND_DC)
            } else {
                (others, ROUND_AC)
            };
            // Never below zero, so the conversion's rounding toward zero is its floor.
            let magnitude = ((x.abs() / step + round) as i32).min(most);
            *level = if x < 0.0 { -magnitude } else { magnitude };
        }
    }

    /// How many of `coefficients`, by rows from the first, [`Quantizer::quantize`] may give
    /// a level that isn't zero: whole rows of the transform `4 << tx` wide, up to the last
    /// that holds a coefficient at or over its step less the rounding; 0 where every
    /// level is zero. Trimming only takes levels away, so it holds for
    /// [`Quantizer::quantize_trimmed`] too.
    pub(crate) fn extent(&self, coefficients: &[f64], tx: usize) -> usize {
        let w = 4usize << tx;
        let denominator = f64::from(denominator(tx));
        let bound = |i: usize, round: f64| f64::from(self.step(i)) / denominator * (1.0 - round);
        let (dc, ac) = (bound(0, ROUND_DC), bound(1, ROUND_AC));
        let over = |row: &[f64]| row.iter().fold(0f64, |most, x| most.max(x.abs())) >= ac;
        match coefficients.chunks(w).rposition(over) {
            Some(row) => (row + 1) * w,
            None if coefficients.first().is_some_and(|x| x.abs() >= dc.min(ac)) => w,
            None => 0,
        }
    }

    /// [`Quantizer::quantize_trimmed`] where only the first `used` coefficients may take a
    /// level ([`Quantizer::extent`]) and `levels` holds zeros: the same levels and end.
    pub(crate) fn quantize_first(
        &self,
        coefficients: &[f64],
        (tx, used): (usize, usize),
        lambda: f64,
        levels: &mut [i32],
    ) -> usize {
        self.quantize_some(coefficients, (tx, used), lambda, levels)
    }

    /// [`Quantizer::quantize`]'s levels as [`trim`] leaves them with `lambda`, and their end of
    /// block. A level of ±1 not worth [`BITS_ONE`] goes whether it is the last or not, so
    /// those go as the levels are made, and only the last ones are left to walk back over.
    pub(crate) fn quantize_trimmed(
        &self,
        coefficients: &[f64],
        tx: usize,
        lambda: f64,
        levels: &mut [i32],
    ) -> usize {
        self.quantize_some(coefficients, (tx, coefficients.len()), lambda, levels)
    }

    /// How a coefficient of the transform `4 << tx` wide other than the first becomes a
    /// level with `lambda`.
    fn rule(&self, tx: usize, lambda: f64) -> Rule {
        let denominator = denominator(tx);
        Rule {
            step: f64::from(self.ac) / f64::from(denominator),
            round: ROUND_AC,
            most: self.most(1, denominator),
            gain: gain(tx),
            worth: lambda * BITS_ONE,
        }
    }

    /// [`Quantizer::rule`], the rule of the first coefficient, whose level is kept whatever
    /// it is worth, and what a level of ±1 must save to be kept as a block's last.
    pub(crate) fn rules(&self, tx: usize, lambda: f64) -> (Rule, Rule, f64) {
        let denominator = denominator(tx);
        let first = Rule {
            step: f64::from(self.dc) / f64::from(denominator),
            round: ROUND_DC,
            most: self.most(0, denominator),
            gain: gain(tx),
            worth: 0.0,
        };
        (self.rule(tx, lambda), first, lambda * self.last)
    }

    /// [`Quantizer::quantize_trimmed`] over the first `used` coefficients, the rest left as
    /// `levels` has them.
    fn quantize_some(
        &self,
        coefficients: &[f64],
        (tx, used): (usize, usize),
        lambda: f64,
        levels: &mut [i32],
    ) -> usize {
        let rule = self.rule(tx, lambda);
        let used = used.min(coefficients.len()).min(levels.len());
        if let (Some(from), Some(into)) = (coefficients.get(..used), levels.get_mut(..used)) {
            simd::quant::levels(simd::level(), from, &rule, into);
        }
        if let (Some(x), Some(first)) = (coefficients.get(..1), levels.get_mut(..1)) {
            self.quantize(x, tx, first);
        }
        let mut end = end_of_block(levels, tx);
        for &p in scan(tx).iter().take(end).rev() {
            let p = usize::from(p);
            let (Some(level), Some(&x)) = (levels.get_mut(p), coefficients.get(p)) else {
                break;
            };
            if *level != 0 {
                if level.abs() != 1 || p == 0 || rule.saved(x.abs()) >= lambda * self.last {
                    break;
                }
                *level = 0;
            }
            end -= 1;
        }
        end
    }

    /// `Dequant` from `levels`, by rows: the first of 7.12.3's ordered steps.
    pub(crate) fn dequantize(&self, levels: &[i32], tx: usize, out: &mut [i32]) {
        // Levels of 16 bits, as nearly every block's are: the steps have 15 bits, so the
        // products fit 32, and the compiler takes several at a time.
        let small = |&l: &i32| l == i32::from(l as i16);
        if levels.iter().fold(true, |all, l| all & small(l)) {
            let limit = 1i32 << (7 + self.bit_depth);
            let (halved, ac) = (denominator(tx) - 1, self.ac as i16);
            for (&level, o) in levels.iter().zip(out.iter_mut()) {
                let dq = i32::from(level as i16) * i32::from(ac);
                let (sign, magnitude) = (dq >> 31, (dq.abs() & 0xFF_FFFF) >> halved);
                *o = ((magnitude ^ sign) - sign).clamp(-limit, limit - 1);
            }
            if let (Some(first), Some(o)) = (levels.get(..1), out.get_mut(..1)) {
                self.dequantize_any(first, tx, o);
            }
        } else {
            self.dequantize_any(levels, tx, out);
        }
    }

    /// [`Quantizer::dequantize`] for levels of any size, one at a time.
    fn dequantize_any(&self, levels: &[i32], tx: usize, out: &mut [i32]) {
        let denominator = denominator(tx);
        let limit = 1i32 << (7 + self.bit_depth);
        for (i, (&level, o)) in levels.iter().zip(out.iter_mut()).enumerate() {
            let dq = i64::from(level) * i64::from(self.step(i));
            let magnitude = ((dq.abs() & 0xFF_FFFF) / i64::from(denominator)) as i32;
            let dq = if dq < 0 { -magnitude } else { magnitude };
            *o = dq.clamp(-limit, limit - 1);
        }
    }
}

/// Drops the levels of ±1 whose few bits buy less than they cost: going backwards in scan
/// order, a level of ±1 becomes 0 where the squared error it saves, in samples, is under
/// `lambda` times the bits it takes (more for the last one, which also moves the end of block).
/// [`Quantizer::quantize_trimmed`] does it as it makes the levels; this is what it must match.
#[cfg(test)]
pub(crate) fn trim(coefficients: &[f64], levels: &mut [i32], tx: usize, step: f64, lambda: f64) {
    let gain = gain(tx);
    let order = scan(tx);
    let mut last = true;
    for &p in order.iter().rev() {
        let p = usize::from(p);
        let (Some(level), Some(&x)) = (levels.get_mut(p), coefficients.get(p)) else {
            continue;
        };
        if *level == 0 {
            continue;
        }
        if level.abs() == 1 && p != 0 {
            let x = x.abs();
            let saved = (x * x - (x - step) * (x - step)) * gain * gain;
            let bits = if last { BITS_LAST } else { BITS_ONE };
            if saved < lambda * bits {
                *level = 0;
                continue;
            }
        }
        last = false;
    }
}

/// How far a coefficient unit moves the samples: by 1/8 of a unit (1/4 at 32 × 32, whose units
/// are halved by dqDenom), as a root of the sum of squares.
fn gain(tx: usize) -> f64 {
    if tx >= 3 { 0.25 } else { 0.125 }
}

/// `dqDenom` (7.12.3) of the square transform `4 << tx` wide.
fn denominator(tx: usize) -> i32 {
    if tx >= 3 { 2 } else { 1 }
}

/// The end of block: one past the last coefficient in scan order that isn't zero.
pub(crate) fn end_of_block(levels: &[i32], tx: usize) -> usize {
    // The largest place of a level that isn't zero: no walk back along the scan, and the
    // compiler takes several levels at a time.
    let placed = levels.iter().zip(places(tx));
    let end = placed.fold(0, |end, (&level, &place)| {
        end.max(if level != 0 { place } else { 0 })
    });
    end as usize
}

/// What [`estimate_bits`] counts for a level of magnitude `level`.
fn level_bits(level: u32) -> f64 {
    match level {
        0 => 0.6,
        1 => 2.2,
        2 => 3.4,
        l => 4.2 + 2.0 * f64::from(l - 2).log2(),
    }
}

/// [`level_bits`] of the magnitudes nearly every level has.
static LEVEL_BITS: LazyLock<[f64; 256]> =
    LazyLock::new(|| std::array::from_fn(|level| level_bits(level as u32)));

/// A rough count of the bits coding `levels`, whose end of block is `eob`, takes, for
/// choosing between ways to code a block: the end of block's position, and per coefficient
/// up to it its level and sign.
pub(crate) fn estimate_bits(levels: &[i32], tx: usize, eob: usize) -> f64 {
    if eob == 0 {
        return 1.0;
    }
    let order = scan(tx);
    let table = &*LEVEL_BITS;
    let mut bits = 2.0 + (eob as f64).log2();
    for &p in order.iter().take(eob) {
        let level = levels
            .get(usize::from(p))
            .copied()
            .unwrap_or(0)
            .unsigned_abs();
        bits += match table.get(level as usize) {
            Some(&bits) => bits,
            None => level_bits(level),
        };
    }
    bits
}

#[cfg(test)]
mod tests;
