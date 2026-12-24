//! `compute_prediction` (5.11.33): an inter block's prediction, a plane at a time, in as
//! many parts as its chroma takes vectors from.

use super::{InterCall, Warp};
use crate::consts::{
    bh4, block_height, block_width, bw4, mi_height_log2, mi_width_log2, mode, refs, subsampled_size,
};
use crate::intra::Call;
use crate::painter::Painter;
use crate::tape::Plan;
use crate::tools::Tool;
use crate::util::at;

/// The intra mode each `interintra_mode` predicts with.
const INTERINTRA_MODES: [usize; 4] = [mode::DC, mode::V, mode::H, mode::SMOOTH];

impl Painter<'_> {
    /// `compute_prediction( )` for an inter block, `warp` being the one fitted to it. An
    /// intra block is predicted a transform block at a time, before its residual is added.
    pub(crate) fn compute_prediction(&mut self, b: &Plan, warp: Option<Warp>) {
        let sb_mask = self.f.sb4 - 1;
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = self.f.sub(plane);
            let plane_size = subsampled_size(b.size(), sx, sy);
            let (n4w, n4h) = (bw4(plane_size), bh4(plane_size));
            let (base_x, base_y) = ((b.col() >> sx) * 4, (b.row() >> sy) * 4);
            if b.ref_frame[1] == refs::INTRA {
                let sub_row = ((b.row() & sb_mask) >> sy) as i32;
                let sub_col = ((b.col() & sb_mask) >> sx) as i32;
                let (have_left, have_above) = b.avail(plane);
                let call = Call {
                    plane,
                    x: base_x,
                    y: base_y,
                    have_left,
                    have_above,
                    have_above_right: self.with.decoded.get(
                        plane,
                        sub_row - 1,
                        sub_col + n4w as i32,
                    ),
                    have_below_left: self.with.decoded.get(
                        plane,
                        sub_row + n4h as i32,
                        sub_col - 1,
                    ),
                    mode: at(&INTERINTRA_MODES, usize::from(b.interintra_mode)),
                    log2_w: 2 + mi_width_log2(plane_size),
                    log2_h: 2 + mi_height_log2(plane_size),
                };
                self.predict_intra(b, &call);
            }
            let mut pred = [block_width(b.size()) >> sx, block_height(b.size()) >> sy];
            let mut cand = [(b.row() >> sy) << sy, (b.col() >> sx) << sx];
            // Only a chroma block over several luma ones covers a neighbour's.
            let some_use_intra = pred != [n4w * 4, n4h * 4]
                && (0..n4h << sy).any(|r| {
                    (0..n4w << sx)
                        .any(|c| self.mi(cand[0] + r, cand[1] + c).ref_frame[0] == refs::INTRA)
                });
            if some_use_intra {
                pred = [n4w * 4, n4h * 4];
                cand = [b.row(), b.col()];
            }
            self.tools
                .hit_if(pred[0] < n4w * 4, Tool::ChromaFromNeighbours);
            for (r, y) in (0..n4h * 4).step_by(pred[1].max(1)).enumerate() {
                for (c, x) in (0..n4w * 4).step_by(pred[0].max(1)).enumerate() {
                    let call = InterCall {
                        plane,
                        x: base_x + x,
                        y: base_y + y,
                        w: pred[0],
                        h: pred[1],
                        cand_row: cand[0] + r,
                        cand_col: cand[1] + c,
                    };
                    self.predict_inter(b, warp, &call);
                }
            }
        }
    }
}
