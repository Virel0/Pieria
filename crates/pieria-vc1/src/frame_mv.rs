//! Motion vectors of interlaced frame pictures: their differentials (clause 10.3.5.4.2.1, as
//! 10.7.3.6 takes them), the candidates gathered from the macroblocks around (10.7.3.5.1 to
//! 10.7.3.5.4) and the predictors computed from them (10.7.3.5.6 and 10.7.3.5.7).

use crate::bits::Bits;
use crate::block::Damaged;
use crate::pic::Pic;
use crate::state::{Mv, MvType};
use crate::vlc::Vlc;

/// Which of a macroblock's vectors is predicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// A 1-MV macroblock's vector.
    Frame,
    /// A 4 Frame MV macroblock's block: 0 top left, 1 top right, 2 bottom left, 3 bottom right.
    FrameBlock(usize),
    /// A 2 Field MV macroblock's top (false) or bottom field vector.
    Field(bool),
    /// A 4 Field MV macroblock's field block, numbered as [`Target::FrameBlock`].
    FieldBlock(usize),
}

/// Reads a motion vector differential (figure 113) with `table`; `extend` is `DMVRANGE`.
pub(crate) fn read_differential(
    bits: &mut Bits<'_>,
    table: &Vlc,
    mvrange: u8,
    extend: u8,
) -> Result<(i32, i32), Damaged> {
    const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
    const OFFSET1: [i32; 9] = [0, 1, 2, 4, 8, 16, 32, 64, 128];
    const OFFSET2: [i32; 9] = [0, 1, 3, 7, 15, 31, 63, 127, 255];
    let index = table.read(bits).ok_or(Damaged)?;
    if index == 71 {
        let (kx, ky) = K.get(usize::from(mvrange)).copied().unwrap_or(K[0]);
        return Ok((bits.read(kx) as i32, bits.read(ky) as i32));
    }
    let mut one = |i: u32, extend: bool| -> i32 {
        if i == 0 {
            return 0;
        }
        let offsets = if extend { &OFFSET2 } else { &OFFSET1 };
        let val = bits.read(i + u32::from(extend)) as i32;
        let sign = -(val & 1);
        (sign ^ ((val >> 1) + offsets.get(i as usize).copied().unwrap_or(0))) - sign
    };
    let dx = one((index + 1) % 9, extend & 1 == 1);
    let dy = one((index + 1) / 9, extend & 2 == 2);
    Ok((dx, dy))
}

/// The average of two field vectors (clause 10.7.3.5.5).
#[inline]
fn average(a: Mv, b: Mv) -> (i32, i32) {
    (
        (i32::from(a.x) + i32::from(b.x) + 1) >> 1,
        (i32::from(a.y) + i32::from(b.y) + 1) >> 1,
    )
}

impl Pic<'_> {
    /// The four vectors of the macroblock at (`mbx`, `mby`) in `grid` with its type, if it
    /// lies in the picture and the slice and isn't intra.
    fn neighbour_mvs(&self, grid: &[Mv], mbx: isize, mby: isize) -> Option<([Mv; 4], MvType)> {
        if mbx < 0 || mby < self.slice_top as isize || mbx as usize >= self.mb_w {
            return None;
        }
        let (mbx, mby) = (mbx as usize, mby as usize);
        let mb = self.st.mbs.get(mby * self.mb_w + mbx)?;
        if mb.intra != 0 {
            return None;
        }
        let w = self.mb_w * 2;
        let get = |b: usize| {
            let at = (mby * 2 + (b >> 1)) * w + mbx * 2 + (b & 1);
            grid.get(at).copied().unwrap_or_default()
        };
        Some(([get(0), get(1), get(2), get(3)], mb.mv_type))
    }

    /// The candidate vectors for `target` of the macroblock at (`mbx`, `mby`), in the order
    /// A, B, C (figures 134 to 144), and how many there are.
    fn frame_candidates(
        &self,
        grid: &[Mv],
        (mbx, mby): (usize, usize),
        target: Target,
    ) -> ([(i32, i32); 3], usize) {
        let (x, y) = (mbx as isize, mby as isize);
        let last = mbx + 1 == self.mb_w;
        let left = self.neighbour_mvs(grid, x - 1, y);
        let top = self.neighbour_mvs(grid, x, y - 1);
        // C is the macroblock above to the right, or in a row's last column above to the left.
        let corner = self.neighbour_mvs(grid, if last { x - 1 } else { x + 1 }, y - 1);
        let own = |b: usize| -> Option<(i32, i32)> {
            let w = self.mb_w * 2;
            let m = grid.get((mby * 2 + (b >> 1)) * w + mbx * 2 + (b & 1))?;
            Some((i32::from(m.x), i32::from(m.y)))
        };
        let v = |m: Mv| (i32::from(m.x), i32::from(m.y));
        // For a frame vector: a field macroblock's two vectors on one side, averaged, or the
        // block `frame` of the others. For a field vector: the vector `field` of a field
        // macroblock, or the block `frame` of the others.
        let at = |m: &[Mv; 4], i: usize| m.get(i).copied().unwrap_or_default();
        let frame_from = |n: Option<([Mv; 4], MvType)>, frame: usize, side: usize| {
            n.map(|(m, t)| {
                if t.field() {
                    average(at(&m, side), at(&m, side + 2))
                } else {
                    v(at(&m, frame))
                }
            })
        };
        let field_from = |n: Option<([Mv; 4], MvType)>, frame: usize, field: usize| {
            n.map(|(m, t)| v(at(&m, if t.field() { field } else { frame })))
        };
        let corner_block = if last { 3 } else { 2 };
        let corner_side = usize::from(last);
        let list: [Option<(i32, i32)>; 3] = match target {
            Target::Frame | Target::FrameBlock(0) => [
                frame_from(left, 1, 1),
                frame_from(top, 2, 0),
                frame_from(corner, corner_block, corner_side),
            ],
            Target::FrameBlock(1) => [
                own(0),
                frame_from(top, 3, 1),
                frame_from(corner, corner_block, corner_side),
            ],
            Target::FrameBlock(2) => [frame_from(left, 3, 1), own(0), own(1)],
            Target::FrameBlock(_) => [own(2), own(0), own(1)],
            Target::Field(false) | Target::FieldBlock(0) => [
                field_from(left, 1, 1),
                field_from(top, 2, 0),
                field_from(corner, corner_block, corner_side),
            ],
            Target::FieldBlock(1) => [
                own(0),
                field_from(top, 3, 1),
                field_from(corner, corner_block, corner_side),
            ],
            Target::Field(true) | Target::FieldBlock(2) => [
                field_from(left, 3, 3),
                field_from(top, 2, 2),
                field_from(corner, corner_block, corner_block),
            ],
            Target::FieldBlock(_) => [
                own(2),
                field_from(top, 3, 3),
                field_from(corner, corner_block, corner_block),
            ],
        };
        let mut valid = [(0, 0); 3];
        let mut count = 0;
        for c in list.into_iter().flatten() {
            if let Some(slot) = valid.get_mut(count) {
                *slot = c;
            }
            count += 1;
        }
        (valid, count)
    }

    /// The predictor of `target`'s vector from `grid` (figures 145 and 147).
    pub(crate) fn predict_frame_mv(
        &self,
        grid: &[Mv],
        at: (usize, usize),
        target: Target,
    ) -> (i32, i32) {
        let (valid, count) = self.frame_candidates(grid, at, target);
        let [a, b, c] = valid;
        let median = (
            crate::mv::median3(a.0, b.0, c.0),
            crate::mv::median3(a.1, b.1, c.1),
        );
        let field = matches!(target, Target::Field(_) | Target::FieldBlock(_));
        if !field {
            return match count {
                0 => (0, 0),
                1 => a,
                _ => median,
            };
        }
        // Field vectors: those pointing to the same field and those to the opposite one, each
        // set in the candidates' order.
        let opposite = |v: &(i32, i32)| v.1 & 4 != 0;
        let used = valid.get(..count).unwrap_or_default();
        let opposites = used.iter().filter(|v| opposite(v)).count();
        let sames = count - opposites;
        let first_same = used
            .iter()
            .find(|v| !opposite(v))
            .copied()
            .unwrap_or((0, 0));
        let first_opposite = used.iter().find(|v| opposite(v)).copied().unwrap_or((0, 0));
        match count {
            0 => (0, 0),
            1 => a,
            3 if sames == 3 || opposites == 3 => median,
            _ if sames >= opposites => first_same,
            _ => first_opposite,
        }
    }
}
