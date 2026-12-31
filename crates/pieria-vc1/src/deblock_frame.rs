//! The loop filter of interlaced frame pictures (clause 10.10.4): every edge is filtered
//! within one field's lines, horizontal edges first, and which edges a block has follows its
//! transform and whether its macroblock's luma blocks hold alternate lines (`FIELDTX`).

use crate::deblock::Picture;
use crate::frame::Frame;
use crate::simd;

/// Both segments of an edge where bit `bit` of `flags` is set.
#[inline]
fn both(flags: u8, bit: usize) -> u8 {
    (flags >> bit & 1) * 3
}

impl Picture<'_> {
    /// Filters macroblock row `mby` of the interlaced frame in `frame`: the horizontal edges of
    /// the row and those between it and the row below, on which every macroblock has to be
    /// decoded, and the vertical edges of the row above, whose lines no horizontal edge still
    /// needs (after the last row, that row's too). The rows are given in turn. `masks` is room to
    /// work in.
    pub(crate) fn filter_interlaced_row(&self, frame: &mut Frame, mby: usize, masks: &mut Vec<u8>) {
        masks.clear();
        masks.resize(self.mb_w * 13, 0);
        self.horizontal(frame, mby, masks);
        if let Some(above) = mby.checked_sub(1) {
            self.vertical(frame, above, masks);
        }
        if mby + 1 == self.mb_h {
            self.vertical(frame, mby, masks);
        }
    }

    /// The horizontal edges of one macroblock row (figures 153 and 155): each line an edge
    /// may lie above is filtered along the row, for the blocks that have an edge there. The
    /// lines go down each field in turn, as the edges of a macroblock do.
    fn horizontal(&self, frame: &mut Frame, mby: usize, masks: &mut [u8]) {
        let w = self.mb_w;
        let row = self.mbs.get(mby * w..mby * w + w).unwrap_or_default();
        let above = mby > 0;
        // For the edges above lines 4 and 5, 8, 9, 12 and 13, and 16 and 17 of the row, two
        // blocks a macroblock; then for lines 4 and 5 of each colour difference plane, and 8 and
        // 9 of both, one.
        let (luma, chroma) = masks.split_at_mut(w * 10);
        let mut set = |i: usize, at: usize, mask: u8| {
            if let Some(to) = luma.get_mut(i * w * 2 + at) {
                *to = mask;
            }
        };
        for (mbx, mb) in row.iter().enumerate() {
            let (across, _) = mb.splits();
            let joins = self.joins_below(mbx, mby);
            for at in [mbx * 2, mbx * 2 + 1] {
                let [upper, lower] = [0, 2].map(|row| both(across, row + (at & 1)));
                if mb.field_tx {
                    // Field blocks: blocks 0 and 1 hold the top field's lines, 2 and 3 the
                    // bottom field's, each with one edge through its middle.
                    set(1, at, upper);
                    set(2, at, lower);
                } else {
                    // Frame blocks: the edge through blocks 0 and 1, between the block rows,
                    // and through blocks 2 and 3.
                    set(0, at, if above { upper } else { 0 });
                    set(1, at, 3);
                    set(2, at, 3);
                    set(3, at, if joins { lower } else { 0 });
                }
                set(4, at, if joins { 3 } else { 0 });
            }
            let inside = |blk| if above && joins { both(across, blk) } else { 0 };
            let edges = [inside(4), inside(5), if joins { 3 } else { 0 }];
            for (i, edge) in edges.into_iter().enumerate() {
                if let Some(to) = chroma.get_mut(i * w + mbx) {
                    *to = edge;
                }
            }
        }
        let mask = |i: usize| luma.get(i * w * 2..(i + 1) * w * 2).unwrap_or_default();
        let y = mby * 16;
        let (data, stride) = frame.plane_mut(0);
        // The line below each edge, counted from the macroblock's first.
        let lines = [4, 5, 8, 9, 12, 13, 16, 17];
        for (line, i) in lines.into_iter().zip([0, 0, 1, 2, 3, 3, 4, 4]) {
            simd::level(data, (y + line) * stride, stride * 2, self.pq(), mask(i));
        }
        if self.luma_only {
            return;
        }
        let mask = |i: usize| chroma.get(i * w..(i + 1) * w).unwrap_or_default();
        let y = mby * 8;
        for plane in 1..3 {
            let (data, stride) = frame.plane_mut(plane);
            for (line, i) in [(4, plane - 1), (5, plane - 1), (8, 2), (9, 2)] {
                simd::level(data, (y + line) * stride, stride * 2, self.pq(), mask(i));
            }
        }
    }

    /// The vertical edges of one macroblock row (figures 154 and 156), those of each line from
    /// left to right.
    fn vertical(&self, frame: &mut Frame, mby: usize, masks: &mut [u8]) {
        let w = self.mb_w;
        let row = self.mbs.get(mby * w..mby * w + w).unwrap_or_default();
        // For each half of the macroblocks' lines, the edges every four samples, the first four
        // samples in: bit 0 for the half's four lines of the top field, bit 1 for the bottom's.
        // Then for each colour difference plane.
        let (luma, chroma) = masks.split_at_mut(w * 8);
        for (mbx, mb) in row.iter().enumerate() {
            let (_, down) = mb.splits();
            let last = if mbx + 1 == w { 0 } else { 3 };
            for half in 0..2 {
                let inner = |column: usize| {
                    if mb.field_tx {
                        down >> column & 1 | (down >> (2 + column) & 1) << 1
                    } else {
                        both(down, half * 2 + column)
                    }
                };
                let edges = [inner(0), 3, inner(1), last];
                let at = (half * w + mbx) * 4;
                if let Some(to) = luma.get_mut(at..at + 4) {
                    to.copy_from_slice(&edges);
                }
            }
            for plane in 0..2 {
                let at = (plane * w + mbx) * 2;
                if let Some(to) = chroma.get_mut(at..at + 2) {
                    to.copy_from_slice(&[both(down, 4 + plane), last]);
                }
            }
        }
        let mut along = |plane: usize, y: usize, masks: &[u8]| {
            let (data, stride) = frame.plane_mut(plane);
            simd::uprights(data, y * stride + 4, (4, stride), true, self.pq(), masks);
        };
        for (half, masks) in luma.chunks(w * 4).enumerate() {
            along(0, mby * 16 + half * 8, masks);
        }
        if self.luma_only {
            return;
        }
        for (plane, masks) in chroma.chunks(w * 2).take(2).enumerate() {
            along(plane + 1, mby * 8, masks);
        }
    }
}
