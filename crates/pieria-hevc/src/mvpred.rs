//! Motion vector prediction (ITU-T H.265, 8.5.3.2): which neighbouring prediction blocks a
//! block may take motion from (6.4.2), merge mode's candidates, and the temporal vector from
//! the collocated picture (8.5.3.2.8 and 8.5.3.2.9).

use crate::picture::{Cell, Motion, RefEntry};
use crate::slice::SliceDecoder;
use crate::slice::cu::Part;
use crate::tools::Tool;

mod amvp;
mod merge;

/// A prediction block and the coding block it is part of.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block {
    /// The coding block's top-left luma sample, and its size.
    pub(crate) cb: [usize; 2],
    pub(crate) cb_size: usize,
    /// The prediction block's top-left luma sample, and its size.
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
    /// `partIdx` and `PartMode`.
    pub(crate) part_idx: usize,
    pub(crate) part: Part,
}

impl Block {
    /// Whether luma sample (`x`, `y`) of the block's own coding block is one it can't take
    /// motion from yet (6.4.2): the second of four blocks can't see the third, decoded after it.
    pub(crate) fn hides(&self, x: usize, y: usize) -> bool {
        self.w * 2 == self.cb_size
            && self.h * 2 == self.cb_size
            && self.part_idx == 1
            && self.cb[1] + self.h <= y
            && self.cb[0] + self.w > x
    }
}

/// The temporal vector a collocated block's vector `mv` gives (8.5.3.2.9): `col` the picture it
/// refers to and `col_poc` its own picture's order count, `current` the picture the vector is
/// wanted for and `poc` the current picture's order count. None if one of the two references
/// is long-term and the other isn't; else the vector, scaled by the two distances unless they
/// are equal or the references are long-term, and whether it was scaled.
pub(crate) fn temporal_vector(
    mv: [i16; 2],
    col: RefEntry,
    col_poc: i32,
    current: RefEntry,
    poc: i32,
) -> Option<([i16; 2], bool)> {
    if current.long_term != col.long_term {
        return None;
    }
    let col_diff = col_poc.wrapping_sub(col.poc);
    let cur_diff = poc.wrapping_sub(current.poc);
    if current.long_term || col_diff == cur_diff {
        return Some((mv, false));
    }
    Some((scaled(mv, col_diff, cur_diff), true))
}

/// The candidate a neighbouring block's vector `mv` to picture `other` gives for a vector to
/// picture `target` (8.5.3.2.7, the candidates that may be scaled): None if one is long-term and the other isn't;
/// else the vector, scaled by the pictures' distances from the current one (`poc`) if they
/// are two short-term pictures, and whether it was scaled.
pub(crate) fn spatial_vector(
    mv: [i16; 2],
    other: RefEntry,
    target: RefEntry,
    poc: i32,
) -> Option<([i16; 2], bool)> {
    if other.long_term != target.long_term {
        return None;
    }
    if other.poc == target.poc || target.long_term {
        return Some((mv, false));
    }
    let (td, tb) = (poc.wrapping_sub(other.poc), poc.wrapping_sub(target.poc));
    Some((scaled(mv, td, tb), true))
}

/// A vector scaled by the ratio of two order count distances, `tb` over `td` (8-179 to 8-183).
pub(crate) fn scaled(mv: [i16; 2], td: i32, tb: i32) -> [i16; 2] {
    let (td, tb) = (td.clamp(-128, 127), tb.clamp(-128, 127));
    if td == 0 {
        return mv;
    }
    let tx = (16384 + (td.abs() >> 1)) / td;
    let factor = ((tb * tx + 32) >> 6).clamp(-4096, 4095);
    mv.map(|v| {
        let product = factor * i32::from(v);
        (product.signum() * ((product.abs() + 127) >> 8)).clamp(-32768, 32767) as i16
    })
}

impl SliceDecoder<'_> {
    /// The motion of the prediction block covering luma sample (`xn`, `yn`), if `b` may take
    /// motion from it (6.4.2): it is decoded, in the same slice and tile, and not intra.
    pub(crate) fn neighbour(&self, b: &Block, xn: i32, yn: i32) -> Option<Motion> {
        if xn < 0 || yn < 0 {
            return None;
        }
        let (x, y) = (xn as usize, yn as usize);
        let [cx, cy] = b.cb;
        let same_cb = (cx..cx + b.cb_size).contains(&x) && (cy..cy + b.cb_size).contains(&y);
        let available = if same_cb {
            !b.hides(x, y)
        } else {
            self.available(b.x, b.y, xn, yn)
        };
        if !available || self.pic.cell(x, y).has(Cell::INTRA) {
            return None;
        }
        Some(self.pic.motion_at(x, y))
    }

    /// The temporal vector for `list` and `ref_idx` of the block at (`x`, `y`), `w` by `h`
    /// (8.5.3.2.8): from the collocated picture's block below and right of it, else from the
    /// one at its centre.
    pub(crate) fn temporal(
        &mut self,
        [x, y, w, h]: [usize; 4],
        list: usize,
        ref_idx: usize,
    ) -> Option<[i16; 2]> {
        if !self.sh.slice_temporal_mvp_enabled {
            return None;
        }
        let (bx, by) = (x + w, y + h);
        let log2 = self.p.ctb_log2;
        let below_right = (y >> log2 == by >> log2 && by < self.lay.height && bx < self.lay.width)
            .then(|| self.collocated(bx, by, list, ref_idx))
            .flatten();
        below_right.or_else(|| self.collocated(x + w / 2, y + h / 2, list, ref_idx))
    }

    /// The vector of the collocated picture's block covering (`x`, `y`), scaled to the
    /// distance of the current block's reference (8.5.3.2.9).
    fn collocated(&mut self, x: usize, y: usize, list: usize, ref_idx: usize) -> Option<[i16; 2]> {
        let col = self.refs.col.as_ref()?;
        let (motion, slice) = col.collocated(x, y)?;
        let from = match (motion.uses(0), motion.uses(1)) {
            (false, _) => 1,
            (true, false) => 0,
            // Both: the list asked for when no reference follows the current picture, else
            // the one the collocated picture isn't in.
            _ if self.refs.no_backward => list,
            _ => usize::from(self.sh.collocated_from_l0),
        };
        let (mv, col_idx) = motion.of(from);
        let col_ref = *slice.refs.get(from)?.get(col_idx)?;
        let current = self.refs.entry(list, ref_idx);
        let (mv, scaled) = temporal_vector(mv, col_ref, col.poc, current, self.poc)?;
        if scaled {
            self.tools.hit(Tool::TemporalScaled);
        }
        Some(mv)
    }
}

#[cfg(test)]
mod tests;
