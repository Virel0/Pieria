//! Palette prediction (7.11.4) and chroma from luma (7.11.5).

use crate::block::{Block, MAP_STRIDE};
use crate::consts::{tx_height, tx_height_log2, tx_width, tx_width_log2};
use crate::ec::Symbols;
use crate::picture::of_either;
use crate::plane::{Plane, Sample};
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, round2};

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
        of_either!(&mut *self.to.picture, p => {
            let to = p.planes.get_mut(plane);
            let rows = to
                .into_iter()
                .flat_map(|to| to.rows_mut(start[0], start[1], w, h));
            for (i, row) in rows.enumerate() {
                let from = (at4[1] * 4 + i) * MAP_STRIDE + at4[0] * 4;
                let indices = map.get(from..).unwrap_or_default();
                for (sample, &index) in row.iter_mut().zip(indices) {
                    *sample = Sample::new(at(&palette, usize::from(index)).into());
                }
            }
        });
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
        let alpha = at(&b.cfl_alpha, plane - 1);
        let max = (1 << self.f.bit_depth) - 1;
        let sub = [self.f.sub_x, self.f.sub_y];
        // The last luma sample each way that has been decoded, of a sample's two.
        let last = [
            b.max_luma_w.saturating_sub(1 << sub[0]),
            b.max_luma_h.saturating_sub(1 << sub[1]),
        ];
        let luma = &mut self.luma;
        let sum = of_either!(&*self.to.picture, p => {
            let [plane, ..] = &p.planes;
            luma_sums(plane, start, sub, last, [w, h], luma)
        });
        let average = round2(sum, (tx_width_log2(tx) + tx_height_log2(tx)) as u32);
        of_either!(&mut *self.to.picture, p => {
            let to = p.planes.get_mut(plane);
            let rows = to
                .into_iter()
                .flat_map(|to| to.rows_mut(start[0], start[1], w, h));
            for (row, luma) in rows.zip(luma.chunks_exact(w)) {
                for (sample, &luma) in row.iter_mut().zip(luma) {
                    // `Round2Signed( ac, 6 )`. An alpha is within 16 and a luma sum 14 bits.
                    let ac = alpha * (luma - average);
                    let scaled = (ac + 32 + (ac >> 31)) >> 6;
                    let sum = Into::<i32>::into(*sample) + scaled;
                    *sample = Sample::new(sum.max(0).min(max));
                }
            }
        });
    }
}

/// The luma over each sample of a chroma block at `start` (across, down), eight times its
/// mean, in rows of `w` in `out`. Gives their sum.
fn luma_sums<T: Sample>(
    luma: &Plane<T>,
    start: [usize; 2],
    [sx, sy]: [usize; 2],
    last: [usize; 2],
    [w, h]: [usize; 2],
    out: &mut [i32],
) -> i32 {
    let mut sum = 0;
    let first = start[0] << sx;
    for (i, out) in out.chunks_exact_mut(w).enumerate().take(h) {
        let y = ((start[1] + i) << sy).min(last[1]);
        let (above, below) = (luma.row(0, y, luma.width), luma.row(0, y + sy, luma.width));
        for (j, out) in out.iter_mut().enumerate() {
            let x = (first + (j << sx)).min(last[0]);
            let mut t = 0i32;
            for line in [above, below].iter().take(1 + sy) {
                for dx in 0..=sx {
                    t += Into::<i32>::into(at(line, x + dx));
                }
            }
            *out = t << (3 - sx - sy);
            sum += *out;
        }
    }
    sum
}
