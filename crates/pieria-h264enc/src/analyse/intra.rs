//! The choice between Intra_16x16, Intra_4x4 and Intra_8x8 luma prediction.

use super::{Analyst, Luma, NO_MODE, Near};
use crate::blocks::{Pattern, bits_8x8, code_4x4, code_8x8, code_16x16, level_bits, part};
use crate::intra::{self, Edges, Modes, filtered, luma_16x16, square_allowed};
use crate::mb::{Kind, Mb};
use crate::pixels::{satd, satd_4x4, satd_8x8, squares};
use crate::plane::Bench;
use crate::tables::BLOCK_XY;

/// Bits of a coded 4x4 or 8x8 mode: one for the predicted mode, else three more.
const SAME: u32 = 1;
const OTHER: u32 = 4;

/// Bits of `mb_type` I_NxN and its transform flag, and of an Intra_16x16 type, about.
const NXN_BITS: u32 = 2;
const I16_BITS: u32 = 4;

/// An Intra_16x16 mode with its prediction and cost.
pub(super) struct Square {
    mode: u8,
    y: [[u8; 16]; 16],
    pub(super) cost: u32,
}

/// A macroblock coded as I_NxN, until a choice takes it.
struct Trial {
    luma: Luma,
    levels: Vec<i16>,
}

impl Analyst {
    /// The best Intra_16x16 mode.
    pub(super) fn best_16x16(&self, source: &[[u8; 16]; 16], near: &Near) -> Square {
        let mut best = Square {
            mode: intra::DC,
            y: [[0; 16]; 16],
            cost: u32::MAX,
        };
        for mode in [2, 0, 1, 3] {
            if square_allowed(mode, near.luma.edges) {
                let y = luma_16x16(&near.luma, mode);
                let cost = satd(source, &y) + self.lambda.of(I16_BITS);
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
        let whole = self.best_16x16(source, near);
        if self.thrift == 0 {
            let four = self.nxn(source, near, whole.cost, false);
            let limit = four.as_ref().map_or(whole.cost, |t| t.luma.cost);
            let eight = self.nxn(source, near, limit, true);
            if let Some(trial) = eight.or(four) {
                out.extend_from_slice(&trial.levels);
                return trial.luma;
            }
        }
        self.whole_intra(source, whole, out)
    }

    /// Codes a macroblock's luma as Intra_16x16.
    pub(super) fn whole_intra(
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
    /// ones before it as they are reconstructed; `None` where that costs `limit` or more.
    fn nxn(&self, source: &[[u8; 16]; 16], near: &Near, limit: u32, eight: bool) -> Option<Trial> {
        let mut bench = Bench::new(&near.luma, near.above_right);
        let mut modes = [0u8; 16];
        let mut rem = [0u8; 16];
        let mut levels = Vec::with_capacity(256);
        let mut pattern = Pattern::default();
        let mut cost = self.lambda.of(NXN_BITS);
        let step = if eight { 4 } else { 1 };
        for (n, (b, &(x, y))) in BLOCK_XY.iter().enumerate().step_by(step).enumerate() {
            let expected = expected(&modes, near, (x, y));
            let edges = edges(near.luma.edges, (x, y), eight);
            let (mode, block_cost, coded) = if eight {
                self.block_8x8(source, &mut bench, (x, y, edges), expected, &mut levels)
            } else {
                self.block_4x4(source, &mut bench, (x, y, edges), expected, &mut levels)
            };
            cost += block_cost;
            if cost >= limit {
                return None;
            }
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
        Some(Trial {
            luma: Luma { mb, y, modes, cost },
            levels,
        })
    }

    /// Codes the 4x4 block at (`x`, `y`), in blocks, with its best mode: that mode, its cost,
    /// and whether it has levels.
    fn block_4x4(
        &self,
        source: &[[u8; 16]; 16],
        bench: &mut Bench,
        (x, y, edges): (usize, usize, Edges),
        expected: u8,
        levels: &mut Vec<i16>,
    ) -> (u8, u32, bool) {
        let (x, y) = (4 * x, 4 * y);
        let source = part(source, (x, y));
        let around = Modes::new(bench.around::<8, 4>((x, y), edges));
        let measure = |p: &[[u8; 4]; 4]| satd_4x4(&source, p);
        let (mode, predicted, cost) = self.best_mode(&around, edges, expected, measure);
        let coded = code_4x4(&source, &predicted, &self.intra, levels);
        bench.put(x, y, coded.as_ref().unwrap_or(&predicted));
        (mode, cost, coded.is_some())
    }

    /// The same for the 8x8 block there.
    fn block_8x8(
        &self,
        source: &[[u8; 16]; 16],
        bench: &mut Bench,
        (x, y, edges): (usize, usize, Edges),
        expected: u8,
        levels: &mut Vec<i16>,
    ) -> (u8, u32, bool) {
        let (x, y) = (4 * x, 4 * y);
        let source = part(source, (x, y));
        let around = Modes::new(filtered(&bench.around::<16, 8>((x, y), edges)));
        let measure = |p: &[[u8; 8]; 8]| satd_8x8(&source, p);
        let (mode, predicted, cost) = self.best_mode(&around, edges, expected, measure);
        let coded = code_8x8(&source, &predicted, &self.intra, levels);
        bench.put(x, y, coded.as_ref().unwrap_or(&predicted));
        (mode, cost, coded.is_some())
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
