//! Overlapped motion compensation (7.11.3.9 and 7.11.3.10): predictions from the motion of
//! the blocks above and left, blended in over a block's top and left edges.

use pieria_av1_tables::{OBMC_MASK_2, OBMC_MASK_4, OBMC_MASK_8, OBMC_MASK_16, OBMC_MASK_32};

use super::{Geometry, Rounding, predict_block};
use crate::consts::{bh4, block, bw4, mi_height_log2, mi_width_log2, refs, subsampled_size};
use crate::painter::Painter;
use crate::picture::of_either;
use crate::plane::Sample;
use crate::tape::Plan;
use crate::util::{at, round2};

/// `get_obmc_mask( length )`.
fn obmc_mask(length: usize) -> &'static [u8] {
    match length {
        2 => &OBMC_MASK_2,
        4 => &OBMC_MASK_4,
        8 => &OBMC_MASK_8,
        16 => &OBMC_MASK_16,
        _ => &OBMC_MASK_32,
    }
}

impl Painter<'_> {
    /// `predict_overlap( )` and the overlap blending process: the region of `size` at
    /// 4x4 block (`x4`, `y4`) predicted from the neighbour at (`cand_row`, `cand_col`) and
    /// blended in, from above for `pass` 0 and from the left for 1.
    fn predict_overlap(
        &mut self,
        plane: usize,
        at4: [usize; 2],
        cand: [usize; 2],
        size: [usize; 2],
        pass: usize,
    ) {
        let mi = self.mi(cand[0], cand[1]);
        let (sub_x, sub_y) = self.f.sub(plane);
        let (pred_x, pred_y) = ((at4[0] * 4) >> sub_x, (at4[1] * 4) >> sub_y);
        let [pred_w, pred_h] = size;
        let Some(reference) = self.f.reference(mi.ref_frame[0]) else {
            return;
        };
        let size = reference.size();
        let g = Geometry {
            x: pred_x,
            y: pred_y,
            w: pred_w,
            h: pred_h,
            sub_x,
            sub_y,
            last_x: ((size[0] + sub_x) >> sub_x).saturating_sub(1),
            last_y: ((size[1] + sub_y) >> sub_y).saturating_sub(1),
        };
        let start = self.f.scale_mv(plane, size, pred_x, pred_y, mi.mv[0]);
        let rounding = Rounding::new(false);
        let mut work = std::mem::take(&mut self.with.work);
        let mut preds = std::mem::take(&mut self.with.preds);
        let [pred, _] = &mut preds;
        reference.picture.wait(start.reach(&g) << sub_y);
        of_either!(reference.picture.view(), p => {
            if let Some(&from) = p.planes.get(plane) {
                predict_block(from, &g, &start, mi.interp_filter, rounding, &mut work, pred);
            }
        });
        let mask = obmc_mask(if pass == 0 { pred_h } else { pred_w });
        of_either!(&mut *self.picture, p => {
            let max = (1 << p.bit_depth) - 1;
            let to = p.planes.get_mut(plane);
            let rows = to
                .into_iter()
                .flat_map(|to| to.rows_mut(pred_x, pred_y, pred_w, pred_h));
            for (i, (out, row)) in rows.zip(pred.chunks_exact(pred_w)).enumerate() {
                for (j, (sample, &p)) in out.iter_mut().zip(row).enumerate() {
                    let m = i32::from(at(mask, if pass == 0 { i } else { j }));
                    let obmc = i32::from(p).max(0).min(max);
                    *sample = Sample::new(round2(m * Into::<i32>::into(*sample) + (64 - m) * obmc, 6));
                }
            }
        });
        self.with.work = work;
        self.with.preds = preds;
    }

    /// The overlapped motion compensation process for a block's plane of `w` by `h` samples.
    pub(super) fn overlapped_motion_compensation(
        &mut self,
        b: &Plan,
        plane: usize,
        w: usize,
        h: usize,
    ) {
        let (sub_x, sub_y) = self.f.sub(plane);
        if b.avail_u && subsampled_size(b.size(), sub_x, sub_y) >= block::B8X8 {
            let limit = mi_width_log2(b.size()).min(4);
            let end = self.f.mi_cols.min(b.col() + b.w4());
            let (mut x4, mut count) = (b.col(), 0);
            while count < limit && x4 < end {
                let cand = [b.row() - 1, x4 | 1];
                let mi = self.mi(cand[0], cand[1]);
                let step4 = bw4(usize::from(mi.size)).clamp(2, 16);
                if mi.ref_frame[0] > refs::INTRA {
                    count += 1;
                    let size = [w.min((step4 * 4) >> sub_x), (h >> 1).min(32 >> sub_y)];
                    self.predict_overlap(plane, [x4, b.row()], cand, size, 0);
                }
                x4 += step4;
            }
        }
        if b.avail_l {
            let limit = mi_height_log2(b.size()).min(4);
            let end = self.f.mi_rows.min(b.row() + b.h4());
            let (mut y4, mut count) = (b.row(), 0);
            while count < limit && y4 < end {
                let cand = [y4 | 1, b.col() - 1];
                let mi = self.mi(cand[0], cand[1]);
                let step4 = bh4(usize::from(mi.size)).clamp(2, 16);
                if mi.ref_frame[0] > refs::INTRA {
                    count += 1;
                    let size = [(w >> 1).min(32 >> sub_x), h.min((step4 * 4) >> sub_y)];
                    self.predict_overlap(plane, [b.col(), y4], cand, size, 1);
                }
                y4 += step4;
            }
        }
    }
}
