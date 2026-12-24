//! Palette prediction (7.11.4) and chroma from luma (7.11.5).

use crate::block::{Block, MAP_STRIDE};
use crate::consts::{tx_height, tx_height_log2, tx_width, tx_width_log2};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, clip1, put, round2, round2_signed};

impl<S: Symbols> Tile<'_, S> {
    /// `predict_palette( plane, startX, startY, x, y, txSz )`.
    pub(crate) fn predict_palette(
        &mut self,
        b: &Block,
        plane: usize,
        start: [usize; 2],
        at4: [usize; 2],
        tx: usize,
    ) {
        let (w, h) = (tx_width(tx), tx_height(tx));
        let palette = at(&b.palette, plane);
        let Some(map) = self.color_map.get(plane.min(1)) else {
            return;
        };
        let Some(to) = self.to.picture.planes.get_mut(plane) else {
            return;
        };
        for i in 0..h {
            let from = (at4[1] * 4 + i) * MAP_STRIDE + at4[0] * 4;
            let indices = map.get(from..from + w).unwrap_or_default();
            for (sample, &index) in to
                .row_mut(start[0], start[1] + i, w)
                .iter_mut()
                .zip(indices)
            {
                *sample = at(&palette, usize::from(index));
            }
        }
    }

    /// `predict_chroma_from_luma( plane, startX, startY, txSz )`.
    pub(crate) fn predict_chroma_from_luma(
        &mut self,
        b: &Block,
        plane: usize,
        start: [usize; 2],
        tx: usize,
    ) {
        self.to.tools.hit(Tool::Cfl);
        let (w, h) = (tx_width(tx), tx_height(tx));
        let (sx, sy) = (self.f.sub_x, self.f.sub_y);
        let alpha = at(&b.cfl_alpha, plane - 1);
        let depth = self.f.bit_depth;
        let [luma_plane, ..] = &self.to.picture.planes;
        let mut luma = std::mem::take(&mut self.scratch);
        let mut sum = 0i32;
        for i in 0..h {
            let luma_y = ((start[1] + i) << sy).min(b.max_luma_h.saturating_sub(1 << sy));
            for j in 0..w {
                let luma_x = ((start[0] + j) << sx).min(b.max_luma_w.saturating_sub(1 << sx));
                let mut t = 0i32;
                for dy in 0..=sy {
                    for dx in 0..=sx {
                        t += i32::from(luma_plane.get(luma_x + dx, luma_y + dy));
                    }
                }
                let v = t << (3 - sx - sy);
                put(&mut luma, i * w + j, v);
                sum += v;
            }
        }
        let average = round2(sum, (tx_width_log2(tx) + tx_height_log2(tx)) as u32);
        if let Some(to) = self.to.picture.planes.get_mut(plane) {
            for i in 0..h {
                let row = to.row_mut(start[0], start[1] + i, w);
                for (j, sample) in row.iter_mut().enumerate() {
                    let ac = i64::from(alpha * (at(&luma, i * w + j) - average));
                    let scaled = round2_signed(ac, 6) as i32;
                    *sample = clip1(i32::from(*sample) + scaled, depth);
                }
            }
        }
        self.scratch = luma;
    }
}
