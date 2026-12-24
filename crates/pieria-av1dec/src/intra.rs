//! Intra prediction (7.11.2): the samples above and left of a transform block gathered into
//! its edges, and the block predicted from them by its mode.

use crate::block::Block;
use crate::consts::mode;
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::{at, put};

mod cfl;
mod directional;
mod plain;

/// How far before its first sample an edge is held: upsampling writes at -2.
const BEFORE: usize = 16;
/// An edge's samples: up to twice 64 + 64, and room either side.
const EDGE: usize = BEFORE + 2 * 128 + 16;

/// `AboveRow` and `LeftCol`, each from index -[`BEFORE`].
#[derive(Debug, Clone)]
pub(crate) struct Edges {
    above: [u16; EDGE],
    left: [u16; EDGE],
}

impl Edges {
    /// `AboveRow[ i ]`.
    #[inline(always)]
    fn above(&self, i: i32) -> i32 {
        i32::from(at(&self.above, (i + BEFORE as i32) as usize))
    }

    /// `LeftCol[ i ]`.
    #[inline(always)]
    fn left(&self, i: i32) -> i32 {
        i32::from(at(&self.left, (i + BEFORE as i32) as usize))
    }

    /// One of the edges: `LeftCol` if `left`.
    fn side(&mut self, left: bool) -> &mut [u16; EDGE] {
        if left {
            &mut self.left
        } else {
            &mut self.above
        }
    }
}

/// What `predict_intra` is called with besides the block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Call {
    pub(crate) plane: usize,
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) have_left: bool,
    pub(crate) have_above: bool,
    pub(crate) have_above_right: bool,
    pub(crate) have_below_left: bool,
    pub(crate) mode: usize,
    pub(crate) log2_w: usize,
    pub(crate) log2_h: usize,
}

impl<S: Symbols> Tile<'_, S> {
    /// The edges of the block `call` describes (the start of 7.11.2.1).
    fn edges(&self, call: &Call, max_x: usize, max_y: usize) -> Edges {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let (x, y) = (call.x, call.y);
        let depth = self.f.bit_depth;
        let Some(plane) = self.to.picture.planes.get(call.plane) else {
            return Edges {
                above: [0; EDGE],
                left: [0; EDGE],
            };
        };
        let mut edges = Edges {
            above: [0; EDGE],
            left: [0; EDGE],
        };
        let n = w + h;
        let above = edges.above.get_mut(BEFORE..BEFORE + n).unwrap_or_default();
        if call.have_above {
            let limit = max_x.min(x + if call.have_above_right { 2 * w } else { w } - 1);
            let row = plane.row(x, y - 1, limit + 1 - x);
            let last = row.last().copied().unwrap_or(0);
            for (i, a) in above.iter_mut().enumerate() {
                *a = row.get(i).copied().unwrap_or(last);
            }
        } else if call.have_left {
            above.fill(plane.get(x - 1, y));
        } else {
            above.fill((1 << (depth - 1)) - 1);
        }
        let left = edges.left.get_mut(BEFORE..BEFORE + n).unwrap_or_default();
        if call.have_left {
            let limit = max_y.min(y + if call.have_below_left { 2 * h } else { h } - 1);
            for (i, l) in left.iter_mut().enumerate() {
                *l = plane.get(x - 1, limit.min(y + i));
            }
        } else if call.have_above {
            left.fill(plane.get(x, y - 1));
        } else {
            left.fill((1 << (depth - 1)) + 1);
        }
        let corner = match (call.have_above, call.have_left) {
            (true, true) => plane.get(x - 1, y - 1),
            (true, false) => plane.get(x, y - 1),
            (false, true) => plane.get(x - 1, y),
            (false, false) => 1 << (depth - 1),
        };
        put(&mut edges.above, BEFORE - 1, corner);
        put(&mut edges.left, BEFORE - 1, corner);
        edges
    }

    /// `predict_intra( plane, x, y, haveLeft, haveAbove, haveAboveRt, haveBelowLft, mode,
    /// log2W, log2H )`.
    pub(crate) fn predict_intra(&mut self, b: &Block, call: &Call) {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let (sx, sy) = self.f.sub(call.plane);
        let max_x = ((self.f.mi_cols * 4) >> sx) - 1;
        let max_y = ((self.f.mi_rows * 4) >> sy) - 1;
        let mut edges = self.edges(call, max_x, max_y);
        let mut pred = std::mem::take(&mut self.pred);
        let depth = self.f.bit_depth;
        let tools = &mut *self.to.tools;
        if call.plane == 0 && b.use_filter_intra {
            tools.hit(Tool::FilterIntra);
            plain::recursive(&edges, &mut pred, w, h, b.filter_intra_mode, depth);
        } else if mode::directional(call.mode) {
            tools.hit(Tool::IntraDirectional);
            self.directional(b, call, &mut edges, &mut pred, [max_x, max_y]);
        } else if matches!(call.mode, mode::SMOOTH | mode::SMOOTH_V | mode::SMOOTH_H) {
            tools.hit(Tool::IntraSmooth);
            plain::smooth(&edges, &mut pred, call);
        } else if call.mode == mode::DC {
            tools.hit(Tool::IntraDc);
            plain::dc(&edges, &mut pred, call, depth);
        } else {
            tools.hit(Tool::IntraPaeth);
            plain::paeth(&edges, &mut pred, w, h);
        }
        if let Some(plane) = self.to.picture.planes.get_mut(call.plane) {
            for (i, row) in pred.chunks_exact(w).take(h).enumerate() {
                let to = plane.row_mut(call.x, call.y + i, w);
                to.copy_from_slice(row.get(..to.len()).unwrap_or_default());
            }
        }
        self.pred = pred;
    }
}

#[cfg(test)]
mod tests;
