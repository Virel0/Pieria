//! The macroblock layer (ITU-T H.264, 7.3.4 and 7.3.5) of a picture that is one slice, as
//! CABAC codes it: each syntax element's binarization (9.3.2) and the contexts of its bins
//! (9.3.3.1), which follow the macroblocks to the left and above.

use super::Cabac;
use super::residual::Category;
use crate::mb::{CHROMA_BITS, CHROMA_DC_BITS, Kind, LUMA_DC_BIT, Mb, Vector};
use crate::tables::BLOCK_XY;

/// The most bits `macroblock_layer()` may take (A.3.1): 128 more than I_PCM's samples.
#[cfg(any(test, debug_assertions))]
pub(crate) const MOST_BITS: usize = 128 + 384 * 8;

/// What later macroblocks' contexts read of one coded before them. A macroblock that isn't
/// there reads as [`Beside::default`] does, but for [`Beside::there`].
#[derive(Debug, Clone, Copy, Default)]
struct Beside {
    there: bool,
    skipped: bool,
    /// An `mb_type` other than I_NxN.
    not_nxn: bool,
    transform_8x8: bool,
    /// `intra_chroma_pred_mode` other than DC.
    chroma_mode: bool,
    cbp: u8,
    /// [`Mb::nonzero`], all ones for I_PCM.
    nonzero: u32,
    /// Each 8x8 block's vector difference, as magnitudes.
    mvd: [[u16; 2]; 4],
}

/// The coder of a picture's macroblocks, taken in raster order.
#[derive(Debug)]
pub(crate) struct Coder {
    cabac: Cabac,
    intra: bool,
    left: Beside,
    /// The macroblock above each column, until the one below it is coded.
    above: Vec<Beside>,
    column: usize,
    /// The quantiser of the macroblock before (`QPY,PRED`).
    qp: u8,
    /// Whether that one coded an `mb_qp_delta` other than 0.
    qp_changed: bool,
}

/// The levels of a row's macroblocks, handed out block by block.
struct Levels<'a>(&'a [i16]);

impl<'a> Levels<'a> {
    fn take(&mut self, n: usize) -> &'a [i16] {
        let (block, rest) = self.0.split_at_checked(n).unwrap_or_default();
        self.0 = rest;
        block
    }
}

impl Coder {
    /// The coder of a slice `width` macroblocks wide, an I slice or a P slice, at `qp`, its
    /// data added to `header`, the slice's bytes up to there.
    pub(crate) fn new(header: Vec<u8>, width: usize, intra: bool, qp: u8) -> Self {
        Self {
            cabac: Cabac::new(header, intra, qp),
            intra,
            left: Beside::default(),
            above: vec![Beside::default(); width],
            column: 0,
            qp,
            qp_changed: false,
        }
    }

    /// Codes a row's macroblocks, the picture's `last` or not, with their `levels`.
    pub(crate) fn row(&mut self, mbs: &[Mb], levels: &[i16], last: bool) {
        self.left = Beside::default();
        self.column = 0;
        let mut levels = Levels(levels);
        for (i, mb) in mbs.iter().enumerate() {
            #[cfg(any(test, debug_assertions))]
            let before = self.cabac.bits();
            let beside = self.macroblock(mb, &mut levels);
            #[cfg(any(test, debug_assertions))]
            debug_assert!(self.cabac.bits() - before <= MOST_BITS, "{mb:?}");
            if let Some(above) = self.above.get_mut(self.column) {
                *above = beside;
            }
            self.left = beside;
            self.column += 1;
            self.cabac.terminate(last && i + 1 == mbs.len());
        }
        debug_assert!(levels.0.is_empty(), "levels left over");
    }

    /// The slice's bytes, its last row coded.
    pub(crate) fn finish(self) -> Vec<u8> {
        self.cabac.finish()
    }

    fn up(&self) -> Beside {
        self.above.get(self.column).copied().unwrap_or_default()
    }

    /// `condTermFlagA + condTermFlagB`, each of a macroblock that is there and `f`.
    fn count(&self, f: impl Fn(&Beside) -> bool) -> usize {
        let term = |b: &Beside| usize::from(b.there && f(b));
        term(&self.left) + term(&self.up())
    }

    fn macroblock(&mut self, mb: &Mb, levels: &mut Levels<'_>) -> Beside {
        if !self.intra {
            let inc = self.count(|b| !b.skipped);
            self.cabac.decision(11 + inc, mb.kind == Kind::PSkip);
        }
        let mut beside = Beside {
            there: true,
            not_nxn: true,
            ..Beside::default()
        };
        if mb.kind == Kind::PSkip {
            beside.skipped = true;
            self.qp_changed = false;
            return beside;
        }
        self.kind(mb);
        if mb.kind == Kind::IPcm {
            self.cabac.raw(levels.take(384).iter().map(|&s| s as u8));
            self.qp_changed = false;
            (beside.cbp, beside.nonzero) = (0x2F, u32::MAX);
            return beside;
        }
        let nxn = mb.kind == Kind::INxN;
        if nxn {
            self.transform_flag(mb.transform_8x8);
            let count = if mb.transform_8x8 { 4 } else { 16 };
            for &rem in mb.rem.iter().take(count) {
                self.cabac.decision(68, rem == 8);
                if rem < 8 {
                    for bit in 0..3 {
                        self.cabac.decision(69, rem >> bit & 1 == 1);
                    }
                }
            }
        }
        if mb.kind.intra() {
            let inc = self.count(|b| b.chroma_mode);
            self.cabac.decision(64 + inc, mb.chroma_mode != 0);
            if mb.chroma_mode != 0 {
                self.cabac.decision(67, mb.chroma_mode != 1);
                if mb.chroma_mode != 1 {
                    self.cabac.decision(67, mb.chroma_mode == 3);
                }
            }
        }
        beside.mvd = self.differences(mb);
        if mb.kind != Kind::I16x16 {
            self.pattern(mb.cbp);
        }
        if !mb.kind.intra() && mb.cbp & 15 != 0 {
            self.transform_flag(mb.transform_8x8);
        }
        beside.not_nxn = !nxn;
        beside.transform_8x8 = mb.transform_8x8;
        beside.chroma_mode = mb.kind.intra() && mb.chroma_mode != 0;
        beside.cbp = mb.cbp;
        beside.nonzero = mb.nonzero;
        if mb.codes_qp() {
            self.quantiser(mb.qp);
            self.residual(mb, levels);
        } else {
            self.qp_changed = false;
        }
        beside
    }

    /// `mb_type` (tables 9-36 to 9-39), with P_8x8's four `sub_mb_type`s.
    fn kind(&mut self, mb: &Mb) {
        let c = &mut self.cabac;
        // P types: ctxIdx 14 says intra, then 15 to 17.
        let mut inter = |bins: [bool; 2]| {
            c.decision(14, false);
            c.decision(15, bins[0]);
            c.decision(if bins[0] { 17 } else { 16 }, bins[1]);
        };
        match mb.kind {
            Kind::P16x16 => inter([false, false]),
            Kind::P8x8 => {
                inter([false, true]);
                for _ in 0..4 {
                    self.cabac.decision(21, true);
                }
            }
            Kind::P8x16 => inter([true, false]),
            Kind::P16x8 => inter([true, true]),
            Kind::PSkip => {}
            Kind::INxN | Kind::I16x16 | Kind::IPcm => self.intra_kind(mb),
        }
    }

    /// An intra `mb_type`, after a prefix in P slices.
    fn intra_kind(&mut self, mb: &Mb) {
        let nxn = mb.kind == Kind::INxN;
        // The contexts of its bins: whether it isn't I_NxN, luma's pattern, chroma's two, and
        // the mode's two.
        let [first, luma, chroma, chroma2, mode, mode2] = if self.intra {
            let inc = self.count(|b| b.not_nxn);
            [3 + inc, 6, 7, 8, 9, 10]
        } else {
            self.cabac.decision(14, true);
            [17, 18, 19, 19, 20, 20]
        };
        let c = &mut self.cabac;
        c.decision(first, !nxn);
        if nxn {
            return;
        }
        c.terminate(mb.kind == Kind::IPcm);
        if mb.kind == Kind::IPcm {
            return;
        }
        c.decision(luma, mb.cbp & 15 != 0);
        c.decision(chroma, mb.cbp >> 4 != 0);
        if mb.cbp >> 4 != 0 {
            c.decision(chroma2, mb.cbp >> 4 == 2);
        }
        c.decision(mode, mb.mode_16x16 & 2 != 0);
        c.decision(mode2, mb.mode_16x16 & 1 != 0);
    }

    fn transform_flag(&mut self, eight: bool) {
        let inc = self.count(|b| b.transform_8x8);
        self.cabac.decision(399 + inc, eight);
    }

    /// The vector differences of an inter macroblock's partitions, and their magnitudes by 8x8
    /// block. `ref_idx` isn't coded, as there is one reference.
    fn differences(&mut self, mb: &Mb) -> [[u16; 2]; 4] {
        let mut own = [[0; 2]; 4];
        let covered: &[usize] = match mb.kind {
            Kind::P16x16 => &[0, 1, 2, 3],
            Kind::P16x8 => &[0, 1],
            Kind::P8x16 => &[0, 2],
            _ => &[0],
        };
        let (left, up) = (self.left, self.up());
        for &first in mb.kind.partitions() {
            let of = |b: &[[u16; 2]; 4], i: usize| b.get(i).copied().unwrap_or_default();
            let a = match first % 2 {
                0 => of(&left.mvd, first + 1),
                _ => of(&own, first - 1),
            };
            let b = match first / 2 {
                0 => of(&up.mvd, first + 2),
                _ => of(&own, first - 2),
            };
            let mvd = mb.mvd.get(first).copied().unwrap_or_default();
            self.difference(mvd, [a[0] + b[0], a[1] + b[1]]);
            for &c in covered {
                if let Some(o) = own.get_mut(first + c) {
                    // Held to what any context can tell apart.
                    *o = mvd.map(|v| v.unsigned_abs().min(64));
                }
            }
        }
        own
    }

    /// `mvd_l0`: each component a unary prefix of up to 9, an Exp-Golomb suffix of order 3 and
    /// a sign (9.3.2.3), the first bin's context by the neighbours' `sums` (9.3.3.1.1.7).
    fn difference(&mut self, mvd: Vector, sums: [u16; 2]) {
        for ((v, sum), base) in mvd.into_iter().zip(sums).zip([40, 47]) {
            let c = &mut self.cabac;
            let inc = match sum {
                0..3 => 0,
                3..=32 => 1,
                _ => 2,
            };
            c.decision(base + inc, v != 0);
            if v == 0 {
                continue;
            }
            let magnitude = u32::from(v.unsigned_abs());
            for (bins, ctx) in (1..9).zip([3, 4, 5, 6, 6, 6, 6, 6]) {
                c.decision(base + ctx, magnitude > bins);
                if magnitude == bins {
                    break;
                }
            }
            if magnitude >= 9 {
                c.exp_golomb(3, magnitude - 9);
            }
            c.bypass(1, u32::from(v < 0));
        }
    }

    /// `coded_block_pattern` (9.3.2.6): a neighbour's block counts if it is there and holds no
    /// levels.
    fn pattern(&mut self, cbp: u8) {
        let (left, up) = (self.left, self.up());
        for b8 in 0..4u8 {
            let empty = |b: &Beside, bit: u8| usize::from(b.there && b.cbp >> bit & 1 == 0);
            let own = |bit: u8| usize::from(cbp >> bit & 1 == 0);
            let a = match b8 % 2 {
                0 => empty(&left, b8 + 1),
                _ => own(b8 - 1),
            };
            let b = match b8 / 2 {
                0 => empty(&up, b8 + 2),
                _ => own(b8 - 2),
            };
            self.cabac.decision(73 + a + 2 * b, cbp >> b8 & 1 == 1);
        }
        let chroma =
            |least: u8| usize::from(left.cbp >> 4 >= least) + 2 * usize::from(up.cbp >> 4 >= least);
        self.cabac.decision(77 + chroma(1), cbp >> 4 != 0);
        if cbp >> 4 != 0 {
            self.cabac.decision(81 + chroma(2), cbp >> 4 == 2);
        }
    }

    /// `mb_qp_delta` for a macroblock at `qp`.
    fn quantiser(&mut self, qp: u8) {
        // The difference is taken modulo 52 (7-37), so the shorter way round.
        let delta = (i32::from(qp) - i32::from(self.qp) + 26).rem_euclid(52) - 26;
        let code = delta.unsigned_abs() * 2 - u32::from(delta > 0);
        let c = &mut self.cabac;
        c.decision(60 + usize::from(self.qp_changed), code != 0);
        for i in 1..=code {
            c.decision(if i == 1 { 62 } else { 63 }, i < code);
        }
        self.qp = qp;
        self.qp_changed = code != 0;
    }

    /// `residual()` (7.3.5.3): luma's DC block, its other blocks, then chroma's.
    fn residual(&mut self, mb: &Mb, levels: &mut Levels<'_>) {
        let own = mb.nonzero;
        let intra = mb.kind.intra();
        let term = |b: &Beside| {
            if b.there {
                b.nonzero
            } else {
                u32::from(intra).wrapping_neg()
            }
        };
        let (left, up) = (term(&self.left), term(&self.up()));
        let bit = |bits: u32, at: u32| (bits >> at & 1) as usize;
        let c = &mut self.cabac;
        if mb.kind == Kind::I16x16 {
            let inc = bit(left, LUMA_DC_BIT) + 2 * bit(up, LUMA_DC_BIT);
            let coded = bit(own, LUMA_DC_BIT) == 1;
            c.coded_block_flag(Category::LumaDc, inc, coded);
            if coded {
                c.residual_block(Category::LumaDc, levels.take(16));
            }
        }
        let category = if mb.kind == Kind::I16x16 {
            Category::LumaAc
        } else {
            Category::Luma4x4
        };
        for (b8, blocks) in BLOCK_XY.as_chunks::<4>().0.iter().enumerate() {
            if mb.cbp >> b8 & 1 == 0 {
                continue;
            }
            if mb.transform_8x8 {
                c.residual_block(Category::Luma8x8, levels.take(64));
                continue;
            }
            for &(x, y) in blocks {
                let at = (4 * y + x) as u32;
                let a = if x == 0 {
                    bit(left, at + 3)
                } else {
                    bit(own, at - 1)
                };
                let b = if y == 0 {
                    bit(up, at + 12)
                } else {
                    bit(own, at - 4)
                };
                block(c, category, a + 2 * b, bit(own, at) == 1, levels);
            }
        }
        if mb.cbp >> 4 != 0 {
            for at in [CHROMA_DC_BITS, CHROMA_DC_BITS + 1] {
                let coded = bit(own, at) == 1;
                let inc = bit(left, at) + 2 * bit(up, at);
                c.coded_block_flag(Category::ChromaDc, inc, coded);
                if coded {
                    c.residual_block(Category::ChromaDc, levels.take(4));
                }
            }
        }
        if mb.cbp >> 4 == 2 {
            for at in CHROMA_BITS..CHROMA_BITS + 8 {
                let (x, y) = (at % 2, at / 2 % 2);
                let a = if x == 0 {
                    bit(left, at + 1)
                } else {
                    bit(own, at - 1)
                };
                let b = if y == 0 {
                    bit(up, at + 2)
                } else {
                    bit(own, at - 2)
                };
                block(c, Category::ChromaAc, a + 2 * b, bit(own, at) == 1, levels);
            }
        }
    }
}

/// Codes a 4x4 block, all of it or all but its DC term, with its `coded_block_flag`.
fn block(c: &mut Cabac, category: Category, inc: usize, coded: bool, levels: &mut Levels<'_>) {
    c.coded_block_flag(category, inc, coded);
    if !coded {
        return;
    }
    let levels = levels.take(16);
    let levels = match category {
        Category::Luma4x4 => levels,
        _ => levels.get(1..).unwrap_or_default(),
    };
    c.residual_block(category, levels);
}
