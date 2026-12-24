//! What local motion a block may take from its neighbours: whether any can overlap it
//! (7.10.3), and the samples a local warp is fitted to (7.10.4).

use crate::block::Block;
use crate::consts::{bh4, block_height, block_width, bw4, refs};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::util::put;

/// `LEAST_SQUARES_SAMPLES_MAX`.
pub(crate) const SAMPLES_MAX: usize = 8;

/// `CandList` with `NumSamples` and `NumSamplesScanned`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WarpSamples {
    /// Each sample: where the neighbour's centre is, and where its vector takes it, as rows
    /// and columns in eighths of a luma sample.
    pub(crate) cand: [[i32; 4]; SAMPLES_MAX],
    pub(crate) count: usize,
    scanned: usize,
}

impl<S: Symbols> Tile<'_, S> {
    /// `has_overlappable_candidates( )`.
    pub(crate) fn has_overlappable_candidates(&self, b: &Block) -> bool {
        let inter = |row: usize, col: usize| self.mi(row, col).ref_frame[0] > refs::INTRA;
        if b.avail_u {
            let end = self.f.mi_cols.min(b.col + b.w4);
            if (b.col..end).step_by(2).any(|x4| inter(b.row - 1, x4 | 1)) {
                return true;
            }
        }
        if b.avail_l {
            let end = self.f.mi_rows.min(b.row + b.h4);
            if (b.row..end).step_by(2).any(|y4| inter(y4 | 1, b.col - 1)) {
                return true;
            }
        }
        false
    }

    /// The add sample process for the neighbour at the block's place plus the deltas.
    fn add_sample(&self, b: &Block, s: &mut WarpSamples, delta_row: i64, delta_col: i64) {
        if s.scanned >= SAMPLES_MAX {
            return;
        }
        let (row, col) = (b.row as i64 + delta_row, b.col as i64 + delta_col);
        if !self.is_inside(row, col) {
            return;
        }
        let (row, col) = (row as usize, col as usize);
        let mi = self.mi(row, col);
        if !mi.written || mi.ref_frame[0] != b.ref_frame[0] || mi.ref_frame[1] != refs::NONE {
            return;
        }
        let size = usize::from(mi.size);
        let (cand_w4, cand_h4) = (bw4(size), bh4(size));
        let cand_row = row & !(cand_h4 - 1);
        let cand_col = col & !(cand_w4 - 1);
        let mid_y = (cand_row * 4 + cand_h4 * 2) as i32 - 1;
        let mid_x = (cand_col * 4 + cand_w4 * 2) as i32 - 1;
        let threshold = (block_width(b.size).max(block_height(b.size)) as i32).clamp(16, 112);
        let mv = self.mi(cand_row, cand_col).mv[0].map(i32::from);
        let own = b.mv[0].map(i32::from);
        let valid = (mv[0] - own[0]).abs() + (mv[1] - own[1]).abs() <= threshold;
        s.scanned += 1;
        if !valid && s.scanned > 1 {
            return;
        }
        put(
            &mut s.cand,
            s.count,
            [mid_y * 8, mid_x * 8, mid_y * 8 + mv[0], mid_x * 8 + mv[1]],
        );
        s.count += usize::from(valid);
    }

    /// `find_warp_samples( )`.
    pub(crate) fn find_warp_samples(&self, b: &Block) -> WarpSamples {
        let mut s = WarpSamples::default();
        let (w4, h4) = (b.w4, b.h4);
        let (mut do_top_left, mut do_top_right) = (true, true);
        if b.avail_u {
            let src_w = bw4(usize::from(self.mi(b.row - 1, b.col).size));
            if w4 <= src_w {
                let col_offset = -((b.col & (src_w - 1)) as i64);
                do_top_left &= col_offset >= 0;
                do_top_right &= col_offset + src_w as i64 <= w4 as i64;
                self.add_sample(b, &mut s, -1, 0);
            } else {
                let mut i = 0;
                while i < w4.min(self.f.mi_cols - b.col) {
                    let src_w = bw4(usize::from(self.mi(b.row - 1, b.col + i).size));
                    self.add_sample(b, &mut s, -1, i as i64);
                    i += w4.min(src_w).max(1);
                }
            }
        }
        if b.avail_l {
            let src_h = bh4(usize::from(self.mi(b.row, b.col - 1).size));
            if h4 <= src_h {
                let row_offset = -((b.row & (src_h - 1)) as i64);
                do_top_left &= row_offset >= 0;
                self.add_sample(b, &mut s, 0, -1);
            } else {
                let mut i = 0;
                while i < h4.min(self.f.mi_rows - b.row) {
                    let src_h = bh4(usize::from(self.mi(b.row + i, b.col - 1).size));
                    self.add_sample(b, &mut s, i as i64, -1);
                    i += h4.min(src_h).max(1);
                }
            }
        }
        if do_top_left {
            self.add_sample(b, &mut s, -1, -1);
        }
        if do_top_right && w4.max(h4) <= 16 {
            self.add_sample(b, &mut s, -1, w4 as i64);
        }
        if s.count == 0 && s.scanned > 0 {
            s.count = 1;
        }
        s
    }
}
