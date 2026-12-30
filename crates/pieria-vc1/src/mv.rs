//! Motion vectors of progressive pictures: their differentials (clause 8.3.5.2.1), their
//! predictors (8.3.5.3), and the colour difference vectors derived from them (8.3.5.4).

use pieria_headers::vc1::MvMode;

use crate::bits::Bits;
use crate::block::Damaged;
use crate::pic::Pic;
use crate::state::Mv;
use crate::vlc::Vlc;

/// What `MVDATA`, `BLKMVDATA`, `BMV1` or `BMV2` codes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MvData {
    /// The differential, in quarter samples.
    pub(crate) dx: i32,
    pub(crate) dy: i32,
    /// Whether the block or macroblock is intra.
    pub(crate) intra: bool,
    /// The `more_present` flag: whether coefficients follow.
    pub(crate) more: bool,
}

/// Table 75's `k_x` and `k_y` by `MVRANGE`.
const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
const SIZE: [u32; 6] = [0, 2, 3, 4, 5, 8];
const OFFSET: [i32; 6] = [0, 1, 3, 7, 15, 31];

/// The middle of three values.
#[inline]
pub(crate) fn median3(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

/// The mean of the middle two of four values, towards zero.
#[inline]
pub(crate) fn median4(v: [i32; 4]) -> i32 {
    let (max, min) = (
        v.into_iter().max().unwrap_or(0),
        v.into_iter().min().unwrap_or(0),
    );
    (v.iter().sum::<i32>() - max - min) / 2
}

/// `value` wrapped into `-range..range`.
#[inline]
pub(crate) fn smod(value: i32, range: i32) -> i32 {
    ((value + range) & (2 * range - 1)) - range
}

/// Reads a motion vector differential (figure 50) with `table`.
pub(crate) fn read_mv_data(
    bits: &mut Bits<'_>,
    table: &Vlc,
    mvrange: u8,
    halfpel: bool,
) -> Result<MvData, Damaged> {
    let mut index = table.read(bits).ok_or(Damaged)? + 1;
    let more = index >= 37;
    if more {
        index -= 37;
    }
    let (kx, ky) = K.get(usize::from(mvrange)).copied().unwrap_or(K[0]);
    let half = u32::from(halfpel);
    let mut d = MvData {
        more,
        ..MvData::default()
    };
    match index {
        0 => {}
        35 => {
            d.dx = bits.read(kx - half) as i32;
            d.dy = bits.read(ky - half) as i32;
        }
        36 => d.intra = true,
        _ => {
            let mut one = |i: usize| -> i32 {
                let hpel = u32::from(halfpel && i == 5);
                let size = SIZE.get(i).copied().unwrap_or(0);
                let val = bits.read(size.saturating_sub(hpel)) as i32;
                let sign = -(val & 1);
                (sign ^ ((val >> 1) + OFFSET.get(i).copied().unwrap_or(0))) - sign
            };
            d.dx = one((index % 6) as usize);
            d.dy = one((index / 6) as usize);
        }
    }
    if halfpel {
        d.dx *= 2;
        d.dy *= 2;
    }
    Ok(d)
}

/// The colour difference vector of a luma vector (clause 8.3.5.4.3), with `FASTUVMC`'s
/// second rounding (8.3.5.4.5) where `fast`.
#[inline]
pub(crate) fn chroma_mv(x: i32, y: i32, fast: bool) -> (i32, i32) {
    let one = |v: i32| {
        let c = (v + i32::from(v & 3 == 3)) >> 1;
        if fast && c & 1 == 1 {
            // To the nearest half or whole sample, towards zero.
            c - c.signum()
        } else {
            c
        }
    };
    (one(x), one(y))
}

impl Pic<'_> {
    /// The motion vector mode in effect: `MVMODE2` where `MVMODE` signals intensity
    /// compensation.
    #[inline]
    pub(crate) fn mv_mode(&self) -> MvMode {
        match self.h.mv_mode {
            MvMode::IntensityCompensation => self.h.mv_mode2,
            mode => mode,
        }
    }

    /// Whether vectors are coded in half samples.
    #[inline]
    pub(crate) fn halfpel(&self) -> bool {
        matches!(self.mv_mode(), MvMode::HalfPel | MvMode::HalfPelBilinear)
    }

    /// The motion vector range in quarter samples (table 75).
    #[inline]
    pub(crate) fn mv_range(&self) -> (i32, i32) {
        match self.h.mvrange {
            0 => (256, 128),
            1 => (512, 256),
            2 => (2048, 512),
            _ => (4096, 1024),
        }
    }

    /// The vector of the luma block at (`bx`, `by`) of `grid`, as a predictor candidate: None
    /// where it lies outside the picture or the slice.
    #[inline]
    fn candidate(&self, grid: &[Mv], bx: isize, by: isize) -> Option<Mv> {
        let w = self.mb_w * 2;
        if bx < 0 || by < (self.slice_top * 2) as isize || bx as usize >= w {
            return None;
        }
        grid.get(by as usize * w + bx as usize).copied()
    }

    /// The candidates A (above), B and C (left) of luma block `blk` of the macroblock at
    /// (`mbx`, `mby`), or of the macroblock itself where `whole` (figures 51 to 53).
    pub(crate) fn candidates(
        &self,
        grid: &[Mv],
        (mbx, mby): (usize, usize),
        blk: usize,
        whole: bool,
    ) -> [Option<Mv>; 3] {
        let (bx, by) = ((mbx * 2) as isize, (mby * 2) as isize);
        let last = mbx + 1 == self.mb_w;
        let get = |dx: isize, dy: isize| self.candidate(grid, bx + dx, by + dy);
        if whole {
            // In a row's last macroblock B is the block above to the left: its block 3, or
            // in a field picture its block 2 (clause 10.3.5.4.3.2).
            let left = if self.field.is_some() { -2 } else { -1 };
            let b = if last { get(left, -1) } else { get(2, -1) };
            return [get(0, -1), b, get(-1, 0)];
        }
        match blk {
            0 => {
                let b = if mbx == 0 { get(1, -1) } else { get(-1, -1) };
                [get(0, -1), b, get(-1, 0)]
            }
            1 => {
                let b = if last { get(0, -1) } else { get(2, -1) };
                [get(1, -1), b, get(0, 0)]
            }
            2 => [get(0, 0), get(1, 0), get(-1, 1)],
            _ => [get(1, 0), get(0, 0), get(0, 1)],
        }
    }

    /// The predictor of luma block `blk`'s vector (or the macroblock's, where `whole`) from
    /// `grid`, pulled back into the picture (clauses 8.3.5.3.3 and 8.3.5.3.4), with the
    /// candidates A and C where hybrid prediction may choose between them (figure 55).
    pub(crate) fn predict_mv(
        &self,
        grid: &[Mv],
        at: (usize, usize),
        blk: usize,
        whole: bool,
    ) -> ((i32, i32), Option<(Mv, Mv)>) {
        let [a, b, c] = self.candidates(grid, at, blk, whole);
        // A one-macroblock-wide picture predicts from above alone.
        let (b, c) = if self.mb_w == 1 { (None, None) } else { (b, c) };
        let v = |m: Option<Mv>| match m {
            Some(m) if !m.intra => (i32::from(m.x), i32::from(m.y)),
            _ => (0, 0),
        };
        let (va, vb, vc) = (v(a), v(b), v(c));
        let (mut px, mut py) = match (a, b, c) {
            (Some(_), None, None) => va,
            (Some(_), ..) => (median3(va.0, vb.0, vc.0), median3(va.1, vb.1, vc.1)),
            (None, _, Some(_)) => vc,
            _ => (0, 0),
        };
        // Pull-back: at least one sample of the predicted block stays in the picture.
        let (x_max, y_max) = ((self.mb_w * 64) as i32 - 4, (self.mb_h * 64) as i32 - 4);
        let (qx, qy, low) = if whole {
            ((at.0 * 64) as i32, (at.1 * 64) as i32, -60)
        } else {
            (
                ((at.0 * 2 + (blk & 1)) * 32) as i32,
                ((at.1 * 2 + (blk >> 1)) * 32) as i32,
                -28,
            )
        };
        if qx + px < low {
            px = low - qx;
        } else if qx + px > x_max {
            px = x_max - qx;
        }
        if qy + py < low {
            py = low - qy;
        } else if qy + py > y_max {
            py = y_max - qy;
        }
        ((px, py), a.zip(c))
    }

    /// Applies hybrid prediction (figure 55) to the predictor `pre`, reading `HYBRIDPRED`
    /// where the predictor lies far from candidate A or C.
    pub(crate) fn hybrid(&mut self, pre: (i32, i32), ac: Option<(Mv, Mv)>) -> (i32, i32) {
        let Some((a, c)) = ac else {
            return pre;
        };
        let far = |m: Mv| {
            let sum = if m.intra {
                pre.0.abs() + pre.1.abs()
            } else {
                (pre.0 - i32::from(m.x)).abs() + (pre.1 - i32::from(m.y)).abs()
            };
            sum > 32
        };
        if far(a) || far(c) {
            let pick = if self.bits.bit() { a } else { c };
            if pick.intra {
                return (0, 0);
            }
            return (i32::from(pick.x), i32::from(pick.y));
        }
        pre
    }

    /// Stores `mv` as luma block `blk`'s vector in `grid`, or as all four blocks' where
    /// `whole`.
    pub(crate) fn store_mv(
        grid: &mut [Mv],
        mb_w: usize,
        at: (usize, usize),
        blk: usize,
        whole: bool,
        mv: Mv,
    ) {
        let w = mb_w * 2;
        let blocks = if whole { 0..4 } else { blk..blk + 1 };
        for b in blocks {
            let (bx, by) = (at.0 * 2 + (b & 1), at.1 * 2 + (b >> 1));
            if let Some(m) = grid.get_mut(by * w + bx) {
                *m = mv;
            }
        }
    }
}

#[cfg(test)]
mod tests;
