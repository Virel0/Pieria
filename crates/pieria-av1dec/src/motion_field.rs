//! The motion field (7.9): the motion vectors of reference frames projected along their
//! own motion to where they point in the frame being decoded, for each reference frame the
//! frame may use; and what a frame keeps of its own vectors for the frames after it (7.19).

use pieria_av1_tables::DIV_MULT;
use pieria_core::{Error, Limits};

use crate::consts::refs;
use crate::frame::{FrameCtx, Mi, Mv};
use crate::plane::Grid;
use crate::util::{at, put, round2_signed};

/// `MAX_FRAME_DISTANCE`, `MFMV_STACK_SIZE`, `MAX_OFFSET_WIDTH` and `REFMVS_LIMIT`.
const MAX_FRAME_DISTANCE: i32 = 31;
const MFMV_STACK_SIZE: i32 = 3;
const MAX_OFFSET_WIDTH: i32 = 8;
const REFMVS_LIMIT: i32 = (1 << 12) - 1;
/// The mark of no vector.
pub(crate) const NO_MV: i16 = i16::MIN;

/// What was projected to an 8x8 block: the vector of the reference frame's block, and how far
/// that block's own reference frame was from it (`refOffset`), 0 where nothing landed.
type Landed = (Mv, u8);

/// `MotionFieldMvs`: for each of `LAST_FRAME` to `ALTREF_FRAME`, a vector for each 8x8 block
/// of the frame. The seven vectors of a block are one vector scaled by the distance to each
/// reference frame, so the block keeps that one, and it is scaled for the frame asked for.
#[derive(Debug, Clone, Default)]
pub(crate) struct MotionField {
    landed: Vec<Landed>,
    /// `get_relative_dist( OrderHint, OrderHints[ dstRef ] )` for each reference frame.
    to_dst: [i32; 8],
    w8: usize,
    h8: usize,
}

impl MotionField {
    /// `MotionFieldMvs[ reference ][ y8 ][ x8 ]`.
    pub(crate) fn get(&self, reference: i8, x8: usize, y8: usize) -> Mv {
        if !(refs::LAST..=refs::ALTREF).contains(&reference) || x8 >= self.w8 || y8 >= self.h8 {
            return [NO_MV; 2];
        }
        match self.landed.get(y8 * self.w8 + x8) {
            Some(&(mv, offset)) if offset > 0 => {
                mv_projection(mv, at(&self.to_dst, reference as usize), i32::from(offset))
            }
            _ => [NO_MV; 2],
        }
    }
}

/// What a frame keeps of the motion of each of its 8x8 blocks (`SavedRefFrames` and
/// `SavedMvs` at the places later frames read): a reference frame, `NONE` for none, and the
/// vector to it.
pub(crate) type SavedMotion = Vec<(i8, Mv)>;

/// The get mv projection process.
pub(crate) fn mv_projection(mv: Mv, numerator: i32, denominator: i32) -> Mv {
    let den = denominator.clamp(0, MAX_FRAME_DISTANCE);
    let num = numerator.clamp(-MAX_FRAME_DISTANCE, MAX_FRAME_DISTANCE);
    let factor = i64::from(num) * i64::from(at(&DIV_MULT, den as usize));
    mv.map(|c| {
        let scaled = round2_signed(i64::from(c) * factor, 14);
        scaled.clamp(-(1 << 14) + 1, (1 << 14) - 1) as i16
    })
}

/// `project( v8, delta, dstSign, max8, maxOff8 )`: where a block lands, if it stays near.
fn project(v8: usize, delta: i16, sign: i32, max8: usize, max_off8: i32) -> Option<usize> {
    let base8 = (v8 as i32 >> 3) << 3;
    let delta = i32::from(delta);
    let offset8 = if delta >= 0 {
        delta >> 6
    } else {
        -((-delta) >> 6)
    };
    let v = v8 as i32 + sign * offset8;
    let near = v >= 0 && v < max8 as i32 && v >= base8 - max_off8 && v < base8 + 8 + max_off8;
    near.then_some(v as usize)
}

impl FrameCtx<'_> {
    /// The projection process for `src` with `sign` as `dstSign`; whether the source frame
    /// could be projected.
    fn project_frame(&self, field: &mut MotionField, src: i8, sign: i32) -> bool {
        let Some(stored) = self.stored(src) else {
            return false;
        };
        if stored.mi_rows != self.mi_rows || stored.mi_cols != self.mi_cols || stored.intra {
            return false;
        }
        let motion = &stored.read().motion;
        let (w8, h8) = (field.w8, field.h8);
        let src_hint = i32::from(at(&self.hdr.order_hints, src as usize));
        let ref_to_cur = self.relative_dist(src_hint, i32::from(self.hdr.order_hint));
        if ref_to_cur.abs() > MAX_FRAME_DISTANCE {
            return true;
        }
        // `refOffset` for each reference frame of the source's blocks, 0 where it isn't valid.
        let offsets: [u8; 8] = std::array::from_fn(|src_ref| {
            let saved_hint = i32::from(at(&stored.order_hints, src_ref));
            let ref_offset = self.relative_dist(src_hint, saved_hint);
            if (1..=MAX_FRAME_DISTANCE).contains(&ref_offset) {
                ref_offset as u8
            } else {
                0
            }
        });
        for y8 in 0..h8 {
            let row = motion.get(y8 * w8..(y8 + 1) * w8).unwrap_or_default();
            for (x8, &(src_ref, mv)) in row.iter().enumerate() {
                let offset = at(&offsets, src_ref.max(0) as usize);
                if src_ref <= refs::INTRA || offset == 0 {
                    continue;
                }
                let proj = mv_projection(mv, ref_to_cur * sign, i32::from(offset));
                let (Some(pos_y), Some(pos_x)) = (
                    project(y8, proj[0], sign, h8, 0),
                    project(x8, proj[1], sign, w8, MAX_OFFSET_WIDTH),
                ) else {
                    continue;
                };
                put(&mut field.landed, pos_y * w8 + pos_x, (mv, offset));
            }
        }
        true
    }

    /// How many vectors the frame's motion field holds, if that is within `limits`.
    pub(crate) fn motion_field_fits(&self, limits: &Limits) -> Result<usize, Error> {
        let (w8, h8) = (self.mi_cols >> 1, self.mi_rows >> 1);
        let count = limits.elements((w8 * h8) as u64, 0)?;
        limits.allocation((count * size_of::<Landed>()) as u64, 0)?;
        Ok(count)
    }

    /// The motion field estimation process.
    pub(crate) fn estimate_motion_field(&self, limits: &Limits) -> Result<MotionField, Error> {
        let (w8, h8) = (self.mi_cols >> 1, self.mi_rows >> 1);
        let count = self.motion_field_fits(limits)?;
        let hint = |r: i8| i32::from(at(&self.hdr.order_hints, r as usize));
        let own = i32::from(self.hdr.order_hint);
        let mut field = MotionField {
            landed: vec![([0; 2], 0); count],
            to_dst: std::array::from_fn(|dst| self.relative_dist(own, hint(dst as i8))),
            w8,
            h8,
        };
        let last_alt = self
            .stored(refs::LAST)
            .map(|s| i32::from(at(&s.order_hints, refs::ALTREF as usize)));
        if last_alt != Some(hint(refs::GOLDEN)) {
            self.project_frame(&mut field, refs::LAST, -1);
        }
        let mut ref_stamp = MFMV_STACK_SIZE - 2;
        for src in [refs::BWDREF, refs::ALTREF2, refs::ALTREF] {
            let ahead = self.relative_dist(hint(src), own) > 0;
            let allowed = src != refs::ALTREF || ref_stamp >= 0;
            if ahead && allowed && self.project_frame(&mut field, src, 1) {
                ref_stamp -= 1;
            }
        }
        if ref_stamp >= 0 {
            self.project_frame(&mut field, refs::LAST2, -1);
        }
        Ok(field)
    }

    /// The motion field motion vector storage process: what the frame's blocks in `mi` keep
    /// for the frames after it.
    pub(crate) fn save_motion(&self, mi: &Grid<Mi>) -> SavedMotion {
        let (w8, h8) = (self.mi_cols >> 1, self.mi_rows >> 1);
        let mut saved = vec![(refs::NONE, [0i16; 2]); w8 * h8];
        let own = i32::from(self.hdr.order_hint);
        // Whether each reference frame comes before the frame in output order.
        let before: [bool; 8] = std::array::from_fn(|r| {
            let hint = i32::from(at(&self.hdr.order_hints, r));
            r as i8 > refs::INTRA && self.relative_dist(hint, own) < 0
        });
        for (y8, slots) in saved.chunks_mut(w8.max(1)).enumerate() {
            let cells = mi.row(2 * y8 + 1).iter().skip(1).step_by(2);
            // Most cells are of the block the one before is of.
            let mut last = None;
            for (slot, cell) in slots.iter_mut().zip(cells) {
                if let Some((_, motion)) = last.filter(|(before, _)| cell.is_with(before)) {
                    *slot = motion;
                    continue;
                }
                let block = mi.kept().get(cell);
                for (r, mv) in block.ref_frame.into_iter().zip(block.mv) {
                    let small = mv.iter().all(|&c| i32::from(c).abs() <= REFMVS_LIMIT);
                    if at(&before, r.max(0) as usize) && small {
                        *slot = (r, mv);
                    }
                }
                last = Some((*cell, *slot));
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests;
