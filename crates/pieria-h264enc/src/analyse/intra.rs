//! The choice between Intra_16x16, Intra_4x4 and Intra_8x8 luma prediction.

use super::{Analyst, Luma, NO_MODE, Near};
use crate::blocks::{Pattern, bits_8x8, code_4x4, code_8x8, code_16x16, level_bits, part};
use crate::intra::{self, Edges, Modes, filtered, luma_16x16, square_allowed};
use crate::mb::{Kind, Mb};
use crate::pixels::{satd, satd_4x4, satd_8x8, squares};
use crate::plane::Bench;
use crate::tables::{BLOCK_XY, MAX_QP};

/// Bits of a coded 4x4 or 8x8 mode: one for the predicted mode, else three more.
const SAME: u32 = 1;
const OTHER: u32 = 4;

/// Bits of `mb_type` I_NxN and its transform flag, and of an Intra_16x16 type, about.
const NXN_BITS: u32 = 2;
const I16_BITS: u32 = 4;

/// The transformed differences, in λs, that something else has to leave in a P or B picture for
/// 8x8 blocks to be tried: under it they gain little for their time.
const TRY_EIGHTS: u32 = 128;

/// An Intra_16x16 mode with its prediction and cost.
pub(super) struct Square {
    mode: u8,
    y: [[u8; 16]; 16],
    cost: u32,
}

impl Analyst {
    /// The best Intra_16x16 mode, or one said to cost `limit` if none costs less.
    fn best_16x16(&self, source: &[[u8; 16]; 16], near: &Near, limit: u32) -> Square {
        let mut best = Square {
            mode: intra::DC,
            y: [[0; 16]; 16],
            cost: limit,
        };
        for mode in [2, 0, 1, 3] {
            if square_allowed(mode, near.luma.edges) {
                let y = luma_16x16(&near.luma, mode);
                let mut cost = self.lambda.of(I16_BITS);
                let halves = source.as_chunks::<8>().0.iter().zip(y.as_chunks().0);
                for (source, y) in halves {
                    // The lower half can't mend what the upper one costs.
                    if cost < best.cost {
                        cost += satd(source, y);
                    }
                }
                if cost < best.cost {
                    best = Square { mode, y, cost };
                }
            }
        }
        best
    }

    /// The best intra coding of a macroblock's luma.
    pub(super) fn intra_luma(
        &self,
        source: &[[u8; 16]; 16],
        near: &Near,
        out: &mut Vec<i16>,
    ) -> Luma {
        let whole = self.best_16x16(source, near, u32::MAX);
        if self.thrift == 0 {
            let start = out.len();
            let four = self.nxn(source, near, whole.cost, false, out);
            let limit = four.as_ref().map_or(whole.cost, |four| four.cost);
            let end = out.len();
            let eight = self.nxn(source, near, limit, true, out);
            if eight.is_some() {
                out.drain(start..end);
            }
            if let Some(luma) = eight.or(four) {
                return luma;
            }
        }
        self.whole_intra(source, whole, out)
    }

    /// The best intra coding of a macroblock's luma in a P or B picture, if it costs less than
    /// `limit`. Of the smaller blocks only 8x8 ones are tried, as 4x4 ones gain nothing there, and
    /// not at the coarsest quantiser, as their levels take more bits than those of inter blocks.
    pub(super) fn intra_under(
        &self,
        limit: u32,
        source: &[[u8; 16]; 16],
        near: &Near,
        out: &mut Vec<i16>,
    ) -> Option<Luma> {
        let whole = self.best_16x16(source, near, limit);
        if self.qp < MAX_QP
            && limit > self.lambda.of(TRY_EIGHTS)
            && let Some(luma) = self.nxn(source, near, whole.cost, true, out)
        {
            return Some(luma);
        }
        (whole.cost < limit).then(|| self.whole_intra(source, whole, out))
    }

    /// Codes a macroblock's luma as Intra_16x16.
    fn whole_intra(
        &self,
        source: &[[u8; 16]; 16],
        Square { mode, mut y, cost }: Square,
        out: &mut Vec<i16>,
    ) -> Luma {
        let pattern = if self.thrift > 0 {
            self.thrifty_16x16(source, &mut y, out)
        } else {
            code_16x16(source, &mut y, (&self.intra, true), out)
        };
        Luma {
            mb: Mb {
                kind: Kind::I16x16,
                mode_16x16: mode,
                qp: self.qp,
                cbp: pattern.cbp,
                nonzero: pattern.nonzero,
                ..Mb::default()
            },
            y,
            modes: [intra::DC; 16],
            cost,
        }
    }

    /// Codes an Intra_16x16 macroblock's luma over `picture`, its prediction, with all its levels,
    /// the blocks' means or nothing, whichever costs the least.
    fn thrifty_16x16(
        &self,
        source: &[[u8; 16]; 16],
        picture: &mut [[u8; 16]; 16],
        out: &mut Vec<i16>,
    ) -> Pattern {
        let (start, before) = (out.len(), *picture);
        let mut best = (Pattern::default(), squares(source, &before));
        for all in [false, true] {
            let (from, mut coded) = (out.len(), before);
            let pattern = code_16x16(source, &mut coded, (&self.intra, all), out);
            let bits = level_bits(out.get(from..).unwrap_or_default(), 16);
            let cost = squares(source, &coded).saturating_add(self.lambda.of_squares(bits));
            if cost < best.1 {
                best = (pattern, cost);
                *picture = coded;
                out.drain(start..from);
            } else {
                out.truncate(from);
            }
        }
        best.0
    }

    /// The macroblock coded block by block with 4x4 or 8x8 prediction, each block from the
    /// ones before it as they are reconstructed; `None`, and nothing in `out`, where that costs
    /// `limit` or more.
    fn nxn(
        &self,
        source: &[[u8; 16]; 16],
        near: &Near,
        limit: u32,
        eight: bool,
        out: &mut Vec<i16>,
    ) -> Option<Luma> {
        let mut bench = Bench::new(&near.luma, near.above_right);
        let mut modes = [0u8; 16];
        let mut rem = [0u8; 16];
        let start = out.len();
        let mut pattern = Pattern::default();
        let (step, count) = if eight { (4, 4) } else { (1, 16) };
        // Each block has the bits of its mode at least.
        let least = self.lambda.of(SAME);
        let mut cost = self.lambda.of(NXN_BITS) + count * least;
        for (n, (b, &(x, y))) in BLOCK_XY.iter().enumerate().step_by(step).enumerate() {
            let expected = expected(&modes, near, (x, y));
            let edges = edges(near.luma.edges, (x, y), eight);
            let left = limit.saturating_sub(cost - least);
            let block = if eight {
                self.block_8x8(source, &mut bench, (x, y, edges), (expected, left), out)
            } else {
                self.block_4x4(source, &mut bench, (x, y, edges), (expected, left), out)
            };
            let Some((mode, block_cost, coded)) = block else {
                out.truncate(start);
                return None;
            };
            cost += block_cost - least;
            if coded {
                pattern.cbp |= 1 << (b / 4);
                pattern.nonzero |= if eight {
                    bits_8x8(b / 4)
                } else {
                    1 << (4 * y + x)
                };
            }
            let size = if eight { 2 } else { 1 };
            for line in modes.as_chunks_mut::<4>().0.iter_mut().skip(y).take(size) {
                line.iter_mut().skip(x).take(size).for_each(|m| *m = mode);
            }
            if let Some(rem) = rem.get_mut(n) {
                *rem = match mode {
                    m if m == expected => 8,
                    m if m > expected => m - 1,
                    m => m,
                };
            }
        }
        let mb = Mb {
            kind: Kind::INxN,
            transform_8x8: eight,
            qp: self.qp,
            cbp: pattern.cbp,
            nonzero: pattern.nonzero,
            rem,
            ..Mb::default()
        };
        let y = bench.block(0, 0);
        Some(Luma { mb, y, modes, cost })
    }

    /// Codes the 4x4 block at (`x`, `y`), in blocks, with its best mode: that mode, its cost,
    /// and whether it has levels; `None` where it costs `limit` or more.
    fn block_4x4(
        &self,
        source: &[[u8; 16]; 16],
        bench: &mut Bench,
        (x, y, edges): (usize, usize, Edges),
        (expected, limit): (u8, u32),
        levels: &mut Vec<i16>,
    ) -> Option<(u8, u32, bool)> {
        let (x, y) = (4 * x, 4 * y);
        let source = part(source, (x, y));
        let around = Modes::new(bench.around::<8, 4>((x, y), edges));
        let measure = |p: &[[u8; 4]; 4]| satd_4x4(&source, p);
        let (mode, predicted, cost) = self.best_mode(&around, edges, expected, measure);
        if cost >= limit {
            return None;
        }
        let coded = code_4x4(&source, &predicted, &self.intra, levels);
        bench.put(x, y, coded.as_ref().unwrap_or(&predicted));
        Some((mode, cost, coded.is_some()))
    }

    /// The same for the 8x8 block there.
    fn block_8x8(
        &self,
        source: &[[u8; 16]; 16],
        bench: &mut Bench,
        (x, y, edges): (usize, usize, Edges),
        (expected, limit): (u8, u32),
        levels: &mut Vec<i16>,
    ) -> Option<(u8, u32, bool)> {
        let (x, y) = (4 * x, 4 * y);
        let source = part(source, (x, y));
        let around = Modes::new(filtered(&bench.around::<16, 8>((x, y), edges)));
        let measure = |p: &[[u8; 8]; 8]| satd_8x8(&source, p);
        let (mode, predicted, cost) = self.best_mode(&around, edges, expected, measure);
        if cost >= limit {
            return None;
        }
        let coded = code_8x8(&source, &predicted, &self.intra, levels);
        bench.put(x, y, coded.as_ref().unwrap_or(&predicted));
        Some((mode, cost, coded.is_some()))
    }

    /// The mode whose prediction costs least by `measure` and its bits.
    fn best_mode<const T: usize, const N: usize>(
        &self,
        around: &Modes<T, N>,
        edges: Edges,
        expected: u8,
        measure: impl Fn(&[[u8; N]; N]) -> u32,
    ) -> (u8, [[u8; N]; N], u32) {
        let mut best = (intra::DC, [[0; N]; N], u32::MAX);
        for mode in (0..9).filter(|&mode| intra::allowed(mode, edges)) {
            let predicted = around.predict(mode);
            let bits = if mode == expected { SAME } else { OTHER };
            let cost = measure(&predicted) + self.lambda.of(bits);
            if cost < best.2 {
                best = (mode, predicted, cost);
            }
        }
        best
    }
}

/// The mode predicted for the block at (`x`, `y`), in 4x4 blocks (8.3.1.1 and 8.3.2.1).
fn expected(modes: &[u8; 16], near: &Near, (x, y): (usize, usize)) -> u8 {
    let own = |x: usize, y: usize| modes.get(4 * y + x).copied();
    let left = match x.checked_sub(1) {
        Some(x) => own(x, y),
        None => near.left_modes.get(y).copied(),
    };
    let above = match y.checked_sub(1) {
        Some(y) => own(x, y),
        None => near.above_modes.get(x).copied(),
    };
    match (left, above) {
        (Some(a), Some(b)) if a != NO_MODE && b != NO_MODE => a.min(b),
        _ => intra::DC,
    }
}

/// Which samples around the block at (`x`, `y`), in 4x4 blocks, are there, `mb` being the
/// macroblock's own edges.
fn edges(mb: Edges, (x, y): (usize, usize), eight: bool) -> Edges {
    // Above and right within the macroblock, whether that block comes before (6.4.11.4).
    let before = if eight {
        x == 0
    } else {
        !matches!((x, y), (3, _) | (1, 1 | 3))
    };
    let last = if eight { 2 } else { 3 };
    Edges {
        left: x > 0 || mb.left,
        top: y > 0 || mb.top,
        top_right: match (x, y) {
            (x, 0) if x == last => mb.top_right,
            (_, 0) => mb.top,
            _ => before,
        },
        top_left: match (x, y) {
            (0, 0) => mb.top_left,
            (_, 0) => mb.top,
            (0, _) => mb.left,
            _ => true,
        },
    }
}
