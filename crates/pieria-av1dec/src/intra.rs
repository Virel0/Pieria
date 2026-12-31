//! Intra prediction (7.11.2): the samples above and left of a transform block gathered into
//! its edges, and the block predicted from them by its mode.

use crate::consts::mode;
use crate::painter::Painter;
use crate::picture::of_either;
use crate::plane::{Plane, Sample};
use crate::tape::Plan;
use crate::tools::Tool;
use crate::util::{at, put};

#[cfg(test)]
mod by_the_book;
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

    /// `AboveRow` from index `from` on, which is -[`BEFORE`] at least.
    #[inline(always)]
    fn above_from(&self, from: i32) -> &[u16] {
        let from = (from + BEFORE as i32) as usize;
        self.above.get(from..).unwrap_or_default()
    }

    /// `LeftCol` from index `from` on, which is -[`BEFORE`] at least.
    #[inline(always)]
    fn left_from(&self, from: i32) -> &[u16] {
        let from = (from + BEFORE as i32) as usize;
        self.left.get(from..).unwrap_or_default()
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

impl Painter<'_> {
    /// The edges of the block `call` describes (the start of 7.11.2.1).
    fn edges(&self, call: &Call, max_x: usize, max_y: usize) -> Edges {
        let edges = of_either!(&*self.picture, p => {
            let plane = p.planes.get(call.plane);
            plane.map(|plane| edges_of(plane, call, [max_x, max_y], self.f.bit_depth))
        });
        edges.unwrap_or(Edges {
            above: [0; EDGE],
            left: [0; EDGE],
        })
    }

    /// `predict_intra( plane, x, y, haveLeft, haveAbove, haveAboveRt, haveBelowLft, mode,
    /// log2W, log2H )`.
    pub(crate) fn predict_intra(&mut self, b: &Plan, call: &Call) {
        let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
        let (sx, sy) = self.f.sub(call.plane);
        let max_x = ((self.f.mi_cols * 4) >> sx) - 1;
        let max_y = ((self.f.mi_rows * 4) >> sy) - 1;
        let mut edges = self.edges(call, max_x, max_y);
        let mut pred = std::mem::take(&mut self.with.pred);
        let depth = self.f.bit_depth;
        let tools = &mut *self.tools;
        if call.plane == 0 && b.use_filter_intra {
            tools.hit(Tool::FilterIntra);
            plain::recursive(
                &edges,
                &mut pred,
                w,
                h,
                usize::from(b.filter_intra_mode),
                depth,
            );
        } else if mode::directional(call.mode) {
            tools.hit(Tool::IntraDirectional);
            self.directional(b, call, &mut edges, &mut pred, [max_x, max_y]);
        } else if matches!(call.mode, mode::SMOOTH | mode::SMOOTH_V | mode::SMOOTH_H) {
            tools.hit(Tool::IntraSmooth);
            if depth == 8 {
                plain::smooth_bytes(&edges, &mut pred, call);
            } else {
                plain::smooth(&edges, &mut pred, call);
            }
        } else if call.mode == mode::DC {
            tools.hit(Tool::IntraDc);
            plain::dc(&edges, &mut pred, call, depth);
        } else {
            tools.hit(Tool::IntraPaeth);
            plain::paeth(&edges, &mut pred, w, h);
        }
        of_either!(&mut *self.picture, p => {
            let to = p.planes.get_mut(call.plane);
            let rows = to
                .into_iter()
                .flat_map(|to| to.rows_mut(call.x, call.y, w, h));
            for (to, row) in rows.zip(pred.chunks_exact(w)) {
                for (to, &p) in to.iter_mut().zip(row) {
                    *to = Sample::new(p.into());
                }
            }
        });
        self.with.pred = pred;
    }
}

/// The edges of the block `call` describes in `plane`, whose last decoded sample each way is
/// `max`.
fn edges_of<T: Sample>(
    plane: &Plane<T>,
    call: &Call,
    [max_x, max_y]: [usize; 2],
    depth: u32,
) -> Edges {
    let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
    let (x, y) = (call.x, call.y);
    let mut edges = Edges {
        above: [0; EDGE],
        left: [0; EDGE],
    };
    let n = w + h;
    let above = edges.above.get_mut(BEFORE..BEFORE + n).unwrap_or_default();
    if call.have_above {
        let limit = max_x.min(x + if call.have_above_right { 2 * w } else { w } - 1);
        let row = plane.row(x, y - 1, limit + 1 - x);
        let last = row.last().copied().unwrap_or_default();
        // The samples there are, and the last of them again after it.
        let (near, far) = above.split_at_mut(row.len().min(n));
        near.iter_mut().zip(row).for_each(|(a, &s)| *a = s.into());
        far.fill(last.into());
    } else if call.have_left {
        above.fill(plane.get(x - 1, y).into());
    } else {
        above.fill((1 << (depth - 1)) - 1);
    }
    let left = edges.left.get_mut(BEFORE..BEFORE + n).unwrap_or_default();
    if call.have_left {
        let limit = max_y.min(y + if call.have_below_left { 2 * h } else { h } - 1);
        // The column's samples down to the limit, a line apart, and the last of them again
        // after it; 0 from where the plane ends, if it ends before.
        let rows = (limit + 1).saturating_sub(y);
        let (mut found, mut last) = (0, T::default());
        if let Some((column, stride)) = plane.from(x - 1, y) {
            let column = column.iter().step_by(stride).take(rows);
            for (l, &s) in left.iter_mut().zip(column) {
                (*l, last) = (s.into(), s);
                found += 1;
            }
        }
        let after = if found == rows { last } else { T::default() };
        left.get_mut(found..).unwrap_or_default().fill(after.into());
    } else if call.have_above {
        left.fill(plane.get(x, y - 1).into());
    } else {
        left.fill((1 << (depth - 1)) + 1);
    }
    let corner = match (call.have_above, call.have_left) {
        (true, true) => plane.get(x - 1, y - 1).into(),
        (true, false) => plane.get(x, y - 1).into(),
        (false, true) => plane.get(x - 1, y).into(),
        (false, false) => 1 << (depth - 1),
    };
    put(&mut edges.above, BEFORE - 1, corner);
    put(&mut edges.left, BEFORE - 1, corner);
    edges
}

#[cfg(test)]
mod tests;
