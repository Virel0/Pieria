//! The macroblock layer's syntax elements as CABAC decodes them: each one's binarization
//! (9.3.2) and the contexts of its bins (9.3.3.1), which follow the neighbouring macroblocks
//! and blocks.

use super::Cabac;
use crate::error::Corrupt;
use crate::layer::{Block, Entropy, Here, Levels};
use crate::picture::{Current, Kind, Layout, MbInfo};
use crate::sample::Sample;
use crate::slice::{Slice, SliceKind};

impl<L: Layout> Cabac<'_, L> {
    /// `mb_skip_flag`: its context counts the neighbours A and B there and not skipped.
    pub(crate) fn skip_flag(
        &mut self,
        s: &Slice<'_>,
        pic: &Current,
        mb: usize,
    ) -> Result<bool, Corrupt> {
        let cond = |above| {
            pic.neighbour::<L>(mb, above, s.num)
                .is_some_and(|n| !pic.mb(n).kind.skip())
        };
        let base = if s.kind == SliceKind::B { 24 } else { 11 };
        let inc = usize::from(cond(false)) + usize::from(cond(true));
        Ok(self.decision(base + inc) == 1)
    }

    /// `ctxIdxInc` of a first bin from macroblocks A and B, each counting when `f` says so.
    #[inline(always)]
    fn inc_ab(&self, pic: &Current, at: Here, f: impl Fn(&MbInfo) -> bool) -> usize {
        let cond = |above| pic.next_to::<L>(at, above).is_some_and(&f);
        usize::from(cond(false)) + usize::from(cond(true))
    }

    /// The rest of an intra `mb_type` in a P or B slice after its first bin, I_NxN ruled out
    /// (tables 9-36 and 9-39, ctxIdxOffset 17 or 32 as `base`): the I_PCM terminate bin, then
    /// Intra_16x16's luma, chroma and mode bins. Gives 1 to 25.
    fn intra_rest(&mut self, base: usize) -> u32 {
        if self.terminate() {
            return 25;
        }
        let luma = u32::from(self.decision(base + 1));
        let mut chroma = u32::from(self.decision(base + 2));
        if chroma != 0 {
            chroma += u32::from(self.decision(base + 2));
        }
        let mode = u32::from(self.decision(base + 3)) << 1 | u32::from(self.decision(base + 3));
        1 + mode + 4 * chroma + 12 * luma
    }

    fn mb_type_i(&mut self, pic: &Current, at: Here) -> u32 {
        let inc = self.inc_ab(pic, at, |m| !matches!(m.kind, Kind::I4x4 | Kind::I8x8));
        if self.decision(3 + inc) == 0 {
            return 0;
        }
        // I slices: the bins after the first use ctxIdx 6 (luma), 7 (chroma), 8 or 9 and 10.
        if self.terminate() {
            return 25;
        }
        let luma = u32::from(self.decision(6));
        let chroma_any = self.decision(7);
        let (chroma, mode) = if chroma_any == 1 {
            let chroma = 1 + u32::from(self.decision(8));
            (
                chroma,
                u32::from(self.decision(9)) << 1 | u32::from(self.decision(10)),
            )
        } else {
            (
                0,
                u32::from(self.decision(9)) << 1 | u32::from(self.decision(10)),
            )
        };
        1 + mode + 4 * chroma + 12 * luma
    }

    /// The suffix of an intra `mb_type` in a P or B slice, its contexts from `base` (17 or 32).
    fn intra_suffix(&mut self, base: usize) -> u32 {
        if self.decision(base) == 0 {
            return 0;
        }
        self.intra_rest(base)
    }

    fn mb_type_p(&mut self) -> u32 {
        if self.decision(14) == 1 {
            return 5 + self.intra_suffix(17);
        }
        if self.decision(15) == 0 {
            if self.decision(16) == 0 { 0 } else { 3 }
        } else if self.decision(17) == 1 {
            1
        } else {
            2
        }
    }

    /// A B slice's `mb_type` (tables 9-37 and 9-39, ctxIdxOffset 27). The third bin's
    /// `ctxIdxInc` comes from the second bin's value (table 9-41): 4 after a 1, 5 after a 0, so
    /// ctxIdx 31 or 32; the bins after it take 32.
    fn mb_type_b(&mut self, pic: &Current, at: Here) -> u32 {
        let inc = self.inc_ab(pic, at, |m| !matches!(m.kind, Kind::BSkip | Kind::BDirect));
        if self.decision(27 + inc) == 0 {
            return 0;
        }
        if self.decision(30) == 0 {
            return 1 + u32::from(self.decision(32));
        }
        let b2 = self.decision(31);
        let v = u32::from(self.decision(32)) << 2
            | u32::from(self.decision(32)) << 1
            | u32::from(self.decision(32));
        if b2 == 0 {
            return 3 + v;
        }
        match v {
            5 => 23 + self.intra_suffix(32),
            6 => 11,
            7 => 22,
            _ => 12 + (v << 1 | u32::from(self.decision(32))),
        }
    }

    /// Whether the 8x8 block holding 4x4 block `i` of the grid, in macroblock `n`, refers to a
    /// picture other than the first of list `list` by a reference index it coded: what
    /// `ref_idx`'s context counts (9.3.3.1.1.6). A field neighbour of a frame macroblock in an
    /// MBAFF frame counts from field index 2, its frame index 1 (9-12).
    fn ref_counts(pic: &Current, (mb, n, x, y): (usize, usize, usize, usize), list: usize) -> bool {
        let m = pic.mb(n);
        if m.kind.skip() || m.kind.intra() {
            return false;
        }
        let b8 = ((y % 4) / 2) * 2 + (x % 4) / 2;
        if m.direct & (1 << b8) != 0 {
            return false;
        }
        let least = if L::PAIRS && m.field && !pic.mb(mb).field {
            1
        } else {
            0
        };
        pic.motion
            .refs
            .get((y / 2) * pic.mbs_x * 2 + x / 2)
            .and_then(|r| r.get(list))
            .is_some_and(|&r| r > least)
    }
}

impl<L: Layout> Entropy for Cabac<'_, L> {
    type L = L;

    fn mb_type(&mut self, s: &Slice<'_>, pic: &Current, at: Here) -> Result<u32, Corrupt> {
        Ok(match s.kind {
            SliceKind::I => self.mb_type_i(pic, at),
            SliceKind::P => self.mb_type_p(),
            SliceKind::B => self.mb_type_b(pic, at),
        })
    }

    fn sub_mb_type(&mut self, s: &Slice<'_>) -> Result<u32, Corrupt> {
        if s.kind != SliceKind::B {
            return Ok(if self.decision(21) == 1 {
                0
            } else if self.decision(22) == 0 {
                1
            } else if self.decision(23) == 1 {
                2
            } else {
                3
            });
        }
        if self.decision(36) == 0 {
            return Ok(0);
        }
        if self.decision(37) == 0 {
            return Ok(1 + u32::from(self.decision(39)));
        }
        if self.decision(38) == 1 {
            if self.decision(39) == 1 {
                return Ok(11 + u32::from(self.decision(39)));
            }
            let v = u32::from(self.decision(39)) << 1 | u32::from(self.decision(39));
            return Ok(7 + v);
        }
        let v = u32::from(self.decision(39)) << 1 | u32::from(self.decision(39));
        Ok(3 + v)
    }

    fn transform_8x8(&mut self, pic: &Current, at: Here) -> Result<bool, Corrupt> {
        let inc = self.inc_ab(pic, at, |m| m.transform_8x8);
        Ok(self.decision(399 + inc) == 1)
    }

    fn intra_mode(&mut self) -> Result<Option<u8>, Corrupt> {
        if self.decision(68) == 1 {
            return Ok(None);
        }
        let mut rem = 0;
        for i in 0..3 {
            rem |= self.decision(69) << i;
        }
        Ok(Some(rem))
    }

    fn chroma_mode(&mut self, pic: &Current, at: Here) -> Result<u8, Corrupt> {
        let inc = self.inc_ab(pic, at, |m| {
            m.kind.intra() && m.kind != Kind::Pcm && m.chroma_mode != 0
        });
        if self.decision(64 + inc) == 0 {
            return Ok(0);
        }
        if self.decision(67) == 0 {
            return Ok(1);
        }
        Ok(2 + self.decision(67))
    }

    fn ref_idx(
        &mut self,
        pic: &Current,
        at: Here,
        list: usize,
        (x, y, before): (usize, usize, u8),
        count: u32,
    ) -> Result<u32, Corrupt> {
        // A neighbour inside the macroblock is of a partition before this one (6.4.11.7); one
        // outside is found from the macroblock's side.
        let counts = |found: Option<(usize, usize, usize)>| {
            found.is_some_and(|(n, x, y)| Self::ref_counts(pic, (at.mb, n, x, y), list))
        };
        let left = match x.checked_sub(1) {
            Some(nx) if x % 4 != 0 => Some((at.mb, nx, y)),
            _ => pic.left_block::<L>(at, y % 4),
        };
        let above = match y.checked_sub(1) {
            Some(ny) if y % 4 != 0 => Some((at.mb, x, ny)),
            _ => pic.above_block::<L>(at, x % 4),
        };
        let searched = |dx: isize, dy: isize| {
            pic.block_at::<L>(x as isize + dx, y as isize + dy, at.mb, before, at.slice)
        };
        debug_assert_eq!((left, above), (searched(-1, 0), searched(0, -1)));
        let inc = usize::from(counts(left)) + 2 * usize::from(counts(above));
        let mut v = 0;
        if self.decision(54 + inc) == 1 {
            v = 1;
            let mut ctx = 58;
            while self.decision(ctx) == 1 {
                v += 1;
                ctx = 59;
                if v >= count {
                    return Err(Corrupt);
                }
            }
        }
        Ok(v)
    }

    fn mvd(
        &mut self,
        pic: &Current,
        at: Here,
        list: usize,
        (x, y, before): (usize, usize, u8),
    ) -> Result<[i32; 2], Corrupt> {
        let mut out = [0; 2];
        let field = pic.mb(at.mb).field;
        // As for `ref_idx`: a neighbour inside the macroblock is next to the block in the grid.
        let left = match x.checked_sub(1) {
            Some(nx) if x % 4 != 0 => Some((at.mb, nx, y)),
            _ => pic.left_block::<L>(at, y % 4),
        };
        let above = match y.checked_sub(1) {
            Some(ny) if y % 4 != 0 => Some((at.mb, x, ny)),
            _ => pic.above_block::<L>(at, x % 4),
        };
        let searched = |dx: isize, dy: isize| {
            pic.block_at::<L>(x as isize + dx, y as isize + dy, at.mb, before, at.slice)
        };
        debug_assert_eq!((left, above), (searched(-1, 0), searched(0, -1)));
        for (comp, o) in out.iter_mut().enumerate() {
            let abs = |found: Option<(usize, usize, usize)>| {
                let (n, nx, ny) = found?;
                let i = ny * pic.w4() + nx;
                let v = pic
                    .mvd
                    .get(i)?
                    .get(list)?
                    .get(comp)
                    .map(|&v| u32::from(v))?;
                // Vertical differences scale between frame and field macroblocks of an MBAFF
                // frame (9-15, 9-16).
                if comp == 0 || !L::PAIRS {
                    return Some(v);
                }
                Some(match (field, pic.mb(n).field) {
                    (false, true) => v * 2,
                    (true, false) => v / 2,
                    _ => v,
                })
            };
            let sum = abs(left).unwrap_or(0) + abs(above).unwrap_or(0);
            let inc = if sum < 3 {
                0
            } else if sum > 32 {
                2
            } else {
                1
            };
            *o = self.mvd_value(if comp == 0 { 40 } else { 47 }, inc)?;
        }
        Ok(out)
    }

    fn cbp(&mut self, pic: &Current, at: Here, _: bool) -> Result<u8, Corrupt> {
        let mut cbp = 0u8;
        let beside = [false, true].map(|above| pic.next_to::<L>(at, above));
        // In raster order the macroblocks left and above hold every block asked for, and their
        // patterns answer: the bits of blocks not coded, none where there is no macroblock.
        let [left_out, above_out] = beside.map(|m| match m {
            Some(m) if m.kind == Kind::Pcm => 0,
            Some(m) if m.kind.skip() => 0xF,
            Some(m) => !m.cbp,
            None => 0,
        });
        let (mx, my) = (at.first.0 / 2, at.first.1 / 2);
        for b8 in 0..4u8 {
            let (col, row) = (usize::from(b8 % 2), usize::from(b8 / 2));
            // Whether the 8x8 block holding a 4x4 block outside the macroblock isn't coded: a
            // bit of its macroblock's pattern, by the block's place in it.
            let outside = |found: Option<(usize, usize, usize)>| -> bool {
                let Some((n, x, y)) = found else {
                    return false;
                };
                let m = pic.mb(n);
                if m.kind == Kind::Pcm {
                    return false;
                }
                let bit = ((y % 4 / 2) * 2 + x % 4 / 2) as u8;
                m.kind.skip() || m.cbp >> bit & 1 == 0
            };
            // The 8x8 block before it in the macroblock, by its bit of the pattern so far.
            let inside = |bit: u8| cbp >> bit & 1 == 0;
            let left = if col != 0 {
                inside(b8 - 1)
            } else if !L::PAIRS {
                left_out >> (b8 + 1) & 1 != 0
            } else {
                outside(pic.left_block::<L>(at, 2 * row))
            };
            let above = if row != 0 {
                inside(b8 - 2)
            } else if !L::PAIRS {
                above_out >> (b8 + 2) & 1 != 0
            } else {
                outside(pic.above_block::<L>(at, 2 * col))
            };
            let searched = |nx: isize, ny: isize| -> bool {
                let Some((n, x, y)) = pic.block_at::<L>(2 * nx, 2 * ny, at.mb, 4 * b8, at.slice)
                else {
                    return false;
                };
                let bit = ((y % 4 / 2) * 2 + x % 4 / 2) as u8;
                let coded = if n == at.mb {
                    cbp >> bit & 1
                } else {
                    let m = pic.mb(n);
                    if m.kind == Kind::Pcm {
                        return false;
                    }
                    if m.kind.skip() { 0 } else { m.cbp >> bit & 1 }
                };
                coded == 0
            };
            let (x, y) = ((mx + col) as isize, (my + row) as isize);
            debug_assert_eq!((left, above), (searched(x - 1, y), searched(x, y - 1)));
            let inc = usize::from(left) + 2 * usize::from(above);
            cbp |= self.decision(73 + inc) << b8;
        }
        let chroma = |m: &MbInfo, two: bool| {
            m.kind == Kind::Pcm
                || (!m.kind.skip()
                    && if two {
                        m.cbp >> 4 == 2
                    } else {
                        m.cbp >> 4 != 0
                    })
        };
        let pair = |two: bool| {
            let [a, b] = beside.map(|m| m.is_some_and(|m| chroma(m, two)));
            usize::from(a) + 2 * usize::from(b)
        };
        if self.decision(77 + pair(false)) == 1 {
            cbp |= (1 + self.decision(77 + 4 + pair(true))) << 4;
        }
        Ok(cbp)
    }

    fn qp_delta(&mut self) -> Result<i32, Corrupt> {
        // The code of the largest change, `-(26 + QpBdOffsetY / 2)` (7.4.5, 9.1.1).
        let most = 52 + L::S::QP_BD_OFFSET as u32;
        let mut k = 0u32;
        if self.decision(60 + usize::from(self.last_qp_delta)) == 1 {
            k = 1;
            let mut ctx = 62;
            while self.decision(ctx) == 1 {
                k += 1;
                ctx = 63;
                if k > most {
                    return Err(Corrupt);
                }
            }
        }
        self.last_qp_delta = k != 0;
        let magnitude = k.div_ceil(2) as i32;
        Ok(if k % 2 == 1 { magnitude } else { -magnitude })
    }

    fn residual(
        &mut self,
        pic: &Current,
        at: Here,
        block: Block,
        out: Levels<'_, L::S>,
        max: usize,
    ) -> Result<u8, Corrupt> {
        self.residual_block(pic, at, block, out, max)
    }

    fn pcm(&mut self, samples: &mut [L::S; 384]) -> Result<(), Corrupt> {
        self.unread();
        self.bits.align();
        for s in samples.iter_mut() {
            *s = L::S::of(self.bits.read(L::S::BITS) as i32);
        }
        if self.bits.overrun() {
            return Err(Corrupt);
        }
        self.start()
    }

    fn no_qp_delta(&mut self) {
        self.last_qp_delta = false;
    }

    fn cabac(&self) -> bool {
        true
    }
}

impl<L: Layout> Cabac<'_, L> {
    /// One component of `mvd_lX` (9.3.2.3): a truncated unary prefix up to 9 with contexts from
    /// `base`, the first by `inc`, then a third-order Exp-Golomb suffix and a sign, bypassed.
    fn mvd_value(&mut self, base: usize, inc: usize) -> Result<i32, Corrupt> {
        if self.decision(base + inc) == 0 {
            return Ok(0);
        }
        let mut v = 1u32;
        let ctx = [3, 4, 5, 6, 6, 6, 6, 6];
        for &c in &ctx {
            if self.decision(base + c) == 0 {
                break;
            }
            v += 1;
        }
        if v >= 9 {
            v += self.exp_golomb(3)?;
        }
        let v = i32::try_from(v).map_err(|_| Corrupt)?;
        Ok(if self.bypass() == 1 { -v } else { v })
    }

    /// A `k`-th order Exp-Golomb value in bypass bins (9.3.2.3).
    pub(crate) fn exp_golomb(&mut self, k: u32) -> Result<u32, Corrupt> {
        let mut e = self.engine();
        let v = e.exp_golomb(k);
        self.put_back(e);
        v
    }
}
