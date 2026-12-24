//! A block's residual (5.11.34 and 5.11.35): its transform blocks in order, the coefficients of
//! each read. The painter predicts them and adds their residuals from the tape.

use pieria_av1_tables::MAX_TX_SIZE_RECT;

use crate::block::Block;
use crate::consts::{
    bh4, block, block_height, block_width, bw4, find_tx_size, subsampled_size, tx, tx_height,
    tx_width,
};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::util::idx;

mod coeffs;
mod scans;
mod tx_type;

pub(crate) use coeffs::Levels;

/// A transform block: its plane, where it starts in the plane's samples, and its size.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TxBlock {
    pub(crate) plane: usize,
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) tx: usize,
}

impl<S: Symbols> Tile<'_, S> {
    /// `get_tx_size( plane, txSz )`.
    pub(crate) fn plane_tx_size(&self, b: &Block, plane: usize, tx_size: usize) -> usize {
        if plane == 0 {
            return tx_size;
        }
        let uv = idx(
            &MAX_TX_SIZE_RECT,
            subsampled_size(b.size, self.f.sub_x, self.f.sub_y),
        );
        if tx_width(uv) == 64 || tx_height(uv) == 64 {
            if tx_width(uv) == 16 {
                return tx::T16X32;
            }
            if tx_height(uv) == 16 {
                return tx::T32X16;
            }
            return tx::T32X32;
        }
        uv
    }

    /// `residual( )`.
    pub(crate) fn residual(&mut self, b: &mut Block) {
        let width_chunks = (block_width(b.size) >> 6).max(1);
        let height_chunks = (block_height(b.size) >> 6).max(1);
        let chunk_size = if width_chunks > 1 || height_chunks > 1 {
            block::B64X64
        } else {
            b.size
        };
        for chunk_y in 0..height_chunks {
            for chunk_x in 0..width_chunks {
                for plane in 0..1 + 2 * usize::from(b.has_chroma) {
                    let tx = if b.lossless {
                        tx::T4X4
                    } else {
                        self.plane_tx_size(b, plane, b.tx_size)
                    };
                    let (step_x, step_y) = (tx_width(tx) >> 2, tx_height(tx) >> 2);
                    let (sx, sy) = self.f.sub(plane);
                    let plane_size = subsampled_size(chunk_size, sx, sy);
                    let base = [(b.col >> sx) * 4, (b.row >> sy) * 4];
                    if b.is_inter && !b.lossless && plane == 0 {
                        let start = [(b.col + (chunk_x << 4)) * 4, (b.row + (chunk_y << 4)) * 4];
                        let size = [bw4(plane_size) * 4, bh4(plane_size) * 4];
                        self.transform_tree(b, start, size);
                        continue;
                    }
                    for y in (0..bh4(plane_size)).step_by(step_y.max(1)) {
                        for x in (0..bw4(plane_size)).step_by(step_x.max(1)) {
                            let at4 = [x + ((chunk_x << 4) >> sx), y + ((chunk_y << 4) >> sy)];
                            self.transform_block(b, plane, base, tx, at4);
                        }
                    }
                }
            }
        }
    }

    /// `transform_tree( startX, startY, w, h )`: the luma transform blocks of an inter block,
    /// by the tree of sizes read for it.
    fn transform_tree(&mut self, b: &mut Block, start: [usize; 2], size: [usize; 2]) {
        let [start_x, start_y] = start;
        let [w, h] = size;
        if start_x >= self.f.mi_cols * 4 || start_y >= self.f.mi_rows * 4 {
            return;
        }
        let luma_tx = usize::from(self.mi(start_y >> 2, start_x >> 2).inter_tx_size);
        if w <= tx_width(luma_tx) && h <= tx_height(luma_tx) {
            let tx = find_tx_size(w, h);
            self.transform_block(b, 0, start, tx, [0, 0]);
            return;
        }
        let (half_w, half_h) = (w / 2, h / 2);
        if w > h {
            self.transform_tree(b, start, [half_w, h]);
            self.transform_tree(b, [start_x + half_w, start_y], [half_w, h]);
        } else if w < h {
            self.transform_tree(b, start, [w, half_h]);
            self.transform_tree(b, [start_x, start_y + half_h], [w, half_h]);
        } else {
            for (dx, dy) in [(0, 0), (half_w, 0), (0, half_h), (half_w, half_h)] {
                self.transform_tree(b, [start_x + dx, start_y + dy], [half_w, half_h]);
            }
        }
    }

    /// `transform_block( plane, baseX, baseY, txSz, x, y )`, `at4` being x and y.
    pub(crate) fn transform_block(
        &mut self,
        b: &mut Block,
        plane: usize,
        base: [usize; 2],
        tx: usize,
        at4: [usize; 2],
    ) {
        let (start_x, start_y) = (base[0] + 4 * at4[0], base[1] + 4 * at4[1]);
        let (sx, sy) = self.f.sub(plane);
        let (row, col) = ((start_y << sy) >> 2, (start_x << sx) >> 2);
        let max_x = (self.f.mi_cols * 4) >> sx;
        let max_y = (self.f.mi_rows * 4) >> sy;
        if start_x >= max_x || start_y >= max_y {
            return;
        }
        let block = TxBlock {
            plane,
            x: start_x,
            y: start_y,
            tx,
        };
        let from = [(b.col >> sx) * 4, (b.row >> sy) * 4];
        let from4 = [(start_x - from[0]) >> 2, (start_y - from[1]) >> 2];
        self.tape.transform(plane, from4, tx);
        if !b.skip {
            self.coeffs(b, &block);
        }
        let (step_x, step_y) = (tx_width(tx) >> 2, tx_height(tx) >> 2);
        let size = tx as u8;
        let at = [col >> sx << sx, row >> sy << sy];
        self.to.mi.spread(at, [step_x, step_y], [sx, sy], |m| {
            if let Some(slot) = m.lf_tx.get_mut(plane) {
                *slot = size;
            }
        });
    }
}
