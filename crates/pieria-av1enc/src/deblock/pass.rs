//! One pass of the deblocking filter over a plane's edges of one direction: where its
//! edges lie and at what size they are filtered (7.14.2, 7.14.3), and the filtering of one
//! edge or of two side by side.

use super::{Area, Edge, LoopFilter, Strength, block_log2, filter_sample, level, lines, tx_log2};
use crate::frame::Grid;
use crate::plane::Samples;
use crate::simd::{self, Level, deblock};

/// One pass over a plane's edges: what filtering an edge needs besides the samples and
/// the place.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pass<'a> {
    plane: usize,
    /// 0 for vertical edges, 1 for horizontal ones.
    pass: usize,
    grid: &'a Grid,
    area: Area,
    strength: Strength,
    /// The instructions eight lines are filtered with.
    level: Level,
}

impl<'a> Pass<'a> {
    /// The pass over `plane`'s edges of one direction; none if its level is 0, which
    /// filters nothing.
    pub(super) fn new(
        plane: usize,
        pass: usize,
        grid: &'a Grid,
        area: Area,
        lf: LoopFilter,
    ) -> Option<Self> {
        let lvl = level(lf, plane, pass);
        (lvl > 0).then(|| Self {
            plane,
            pass,
            grid,
            area,
            strength: Strength::new(lvl, lf.sharpness),
            level: simd::level(),
        })
    }

    /// How many 4 × 4 luma rows or columns lie between two places of the plane that can
    /// hold an edge.
    pub(super) fn next(&self) -> usize {
        1 << usize::from(self.plane > 0)
    }

    /// Whether there is an edge to filter at 4 × 4 block `row`, `col` of the luma plane
    /// (7.14.2), with its filter size if so (7.14.3), and what [`filter_edge`] gives.
    #[inline(always)]
    pub(super) fn find(&self, row: usize, col: usize) -> (Option<usize>, usize) {
        let (plane, pass, area) = (self.plane, self.pass, self.area);
        let sub = usize::from(plane > 0);
        let next = 1 << sub;
        let (x, y) = (col * 4, row * 4);
        let on_screen =
            x < area.width && y < area.height && !(pass == 0 && x == 0) && !(pass == 1 && y == 0);
        if !on_screen {
            return (None, next);
        }
        let (dx, dy) = if pass == 0 { (1, 0) } else { (0, 1) };
        let (row, col) = (row | sub, col | sub);
        let (xp, yp) = (x >> sub, y >> sub);
        let here = self.grid.entry(row, col);
        let tx = tx_log2(here, plane);
        let along = if pass == 0 { xp } else { yp };
        let block_edge = along % (1 << block_log2(here, plane)) == 0;
        let tx_edge = along % (1 << tx) == 0;
        // The transform block's width in 4 × 4 luma columns, where this column is its first.
        let across = if xp % (1 << tx) == 0 {
            (((1usize << tx) >> 2) << sub).max(next)
        } else {
            next
        };
        if !tx_edge {
            return (None, across);
        }
        let step = if pass == 0 { across } else { next };
        if !(block_edge || !here.skip || !here.inter) {
            return (None, step);
        }
        let prev = self.grid.entry(row - (dy << sub), col - (dx << sub));
        let base = 1usize << tx.min(tx_log2(prev, plane));
        (Some(base.min(if plane == 0 { 16 } else { 8 })), step)
    }

    /// Whether the place after the 4 × 4 row or column `at`, along the lines of this pass's
    /// edges (the next row for vertical edges, the next column for horizontal ones), lies
    /// in the same blocks as `at` and inside the frame, so that [`Pass::find`] gives for an
    /// edge there what it gives at `at`. Luma blocks are 8 × 8 or more and lie at multiples
    /// of their size, so an even row or column and the one after share theirs; chroma's
    /// 4 × 4 blocks share none.
    pub(super) fn shared(&self, at: usize) -> bool {
        let within = if self.pass == 0 {
            self.area.height
        } else {
            self.area.width
        };
        self.plane == 0 && at.is_multiple_of(2) && (at + 1) * 4 < within
    }

    /// Where the lines of the edge at `row`, `col` lie, filtered at `size`.
    fn at(&self, (row, col): (usize, usize), size: usize) -> lines::At {
        let sub = usize::from(self.plane > 0);
        let reach = deblock::reach(size, self.plane > 0);
        lines::At {
            x: (col * 4) >> sub,
            y: (row * 4) >> sub,
            vertical: self.pass == 0,
            reach,
        }
    }

    /// Filters at `size` the edge at `row`, `col` and the one after it as one edge of eight
    /// lines; not if the plane doesn't hold them all.
    pub(super) fn pair(&self, p: &mut impl Samples, place: (usize, usize), size: usize) -> bool {
        let at = self.at(place, size);
        let chroma = self.plane > 0;
        // A vertical edge's rows from a register's worth of samples before it, a
        // horizontal one's columns from as far above it as the filter reads.
        let (x, y, width, rows) = if at.vertical {
            let before = deblock::Eight::before(size);
            let Some(x) = at.x.checked_sub(before) else {
                return false;
            };
            (x, at.y, 2 * before, 8)
        } else {
            let Some(y) = at.y.checked_sub(at.reach) else {
                return false;
            };
            (at.x, y, 8, 2 * at.reach)
        };
        let Some((block, stride)) = p.block_mut(x, y, width, rows) else {
            return false;
        };
        let mut eight = deblock::Eight {
            block,
            stride,
            vertical: at.vertical,
            size,
            chroma,
        };
        deblock::filter(self.level, &mut eight, self.strength, self.area.bit_depth)
    }

    /// Filters at `size` the edge at `row`, `col`: its four lines at once where the plane
    /// holds them all, else sample by sample.
    pub(super) fn edge(&self, p: &mut impl Samples, place: (usize, usize), size: usize) {
        let at = self.at(place, size);
        let (chroma, depth) = (self.plane > 0, self.area.bit_depth);
        if let Some(mut four) = lines::gather(p, at) {
            let changed = lines::filter(&mut four, size, chroma, self.strength, depth);
            lines::scatter(p, at, &four, changed.unsigned_abs());
            return;
        }
        let (dx, dy) = if self.pass == 0 { (1, 0) } else { (0, 1) };
        for i in 0..4 {
            let edge = Edge {
                x: at.x + dy * i,
                y: at.y + dx * i,
                across: (dx, dy),
                size,
                chroma: self.plane > 0,
            };
            filter_sample(p, edge, self.strength, self.area.bit_depth);
        }
    }
}
