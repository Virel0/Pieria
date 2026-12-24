//! The deblocking filter (ITU-T H.265, 8.7.2): every vertical edge of a row of coding tree
//! blocks, then every horizontal one, on the 8x8 sample grid, from the edges, modes, motion and
//! QPs the blocks left as they were decoded. Row after row this gives what every vertical edge
//! of the picture, then every horizontal one gives: a horizontal edge changes three lines each
//! side of it, so none reaches a line whose vertical edges aren't filtered yet, or another
//! horizontal edge's samples.

use pieria_headers::hevc::Pps;

use crate::grid::Grid;
use crate::layout::Layout;
use crate::picture::{Cell, Current, Motion, NO_SLICE, RefEntry, SliceInfo};
use crate::plane::{Plane, of_either};
use crate::simd;
use crate::slice::chroma_qp;
use crate::tools::{Tool, Tools};

pub(crate) mod edge;

use edge::{Edge, Place, Rules};

/// `tC′` by Q (table 8-12).
const TC: [u8; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];

/// `β′` by Q (table 8-12).
fn beta(q: i32) -> i32 {
    match q {
        ..16 => 0,
        16..=28 => q - 10,
        _ => 2 * q - 38,
    }
}

/// The pictures a block predicts from, by slot, and its vectors; fewer than two where it uses
/// one list or none.
fn references(m: &Motion, lists: &[[RefEntry; 16]; 2]) -> ([Option<u8>; 2], [[i16; 2]; 2]) {
    let mut refs = [None; 2];
    for (list, r) in refs.iter_mut().enumerate() {
        if m.uses(list) {
            let (_, idx) = m.of(list);
            *r = lists.get(list).and_then(|l| l.get(idx)).map(|e| e.slot);
        }
    }
    (refs, m.mv)
}

/// Whether two vectors differ by a whole luma sample or more either way.
fn apart(a: [i16; 2], b: [i16; 2]) -> bool {
    (i32::from(a[0]) - i32::from(b[0])).abs() >= 4 || (i32::from(a[1]) - i32::from(b[1])).abs() >= 4
}

/// Whether the motion either side of an edge differs enough to filter it (8.7.2.4's third
/// case): other pictures, another number of vectors, or vectors a sample or more apart.
fn motion_differs(
    p: ([Option<u8>; 2], [[i16; 2]; 2]),
    q: ([Option<u8>; 2], [[i16; 2]; 2]),
) -> bool {
    let ([p0, p1], [pv0, pv1]) = p;
    let ([q0, q1], [qv0, qv1]) = q;
    let count = |a: Option<u8>, b: Option<u8>| usize::from(a.is_some()) + usize::from(b.is_some());
    if count(p0, p1) != count(q0, q1) {
        return true;
    }
    match count(p0, p1) {
        0 => false,
        1 => {
            let (pr, pv) = if p0.is_some() { (p0, pv0) } else { (p1, pv1) };
            let (qr, qv) = if q0.is_some() { (q0, qv0) } else { (q1, qv1) };
            pr != qr || apart(pv, qv)
        }
        _ => {
            if !((p0 == q0 && p1 == q1) || (p0 == q1 && p1 == q0)) {
                return true;
            }
            if p0 != p1 {
                if p0 == q0 {
                    apart(pv0, qv0) || apart(pv1, qv1)
                } else {
                    apart(pv0, qv1) || apart(pv1, qv0)
                }
            } else {
                (apart(pv0, qv0) || apart(pv1, qv1)) && (apart(pv0, qv1) || apart(pv1, qv0))
            }
        }
    }
}

/// What filtering a picture reads besides the picture.
pub(crate) struct Deblock<'a> {
    pub(crate) lay: &'a Layout,
    pub(crate) pps: &'a Pps,
    pub(crate) tools: &'a mut Tools,
}

/// A 4x4 block beside an edge.
#[derive(Clone, Copy)]
struct Beside {
    cell: Cell,
    /// Its place, in 4x4 blocks.
    x4: usize,
    y4: usize,
}

/// The slices and motion an edge's strength hangs on.
struct Blocks<'a> {
    lay: &'a Layout,
    motion: &'a Grid<Motion>,
    ctb_slice: &'a [u32],
    slices: &'a [SliceInfo],
}

impl Blocks<'_> {
    /// The slice that decoded the coding tree block block `b` is in, if one did.
    #[inline(always)]
    fn slice(&self, b: Beside) -> Option<&SliceInfo> {
        let ctb = self.lay.ctb_at(b.x4 * 4, b.y4 * 4);
        let i = self.ctb_slice.get(ctb).copied().unwrap_or(NO_SLICE);
        self.slices.get(i as usize)
    }

    /// The boundary filtering strength between blocks `p` and `q` (8.7.2.4).
    #[inline(always)]
    fn strength(&self, p: Beside, q: Beside, transform: bool) -> i32 {
        let either = p.cell.flags | q.cell.flags;
        if either & Cell::INTRA != 0 {
            2
        } else if transform && either & Cell::CODED != 0 {
            1
        } else {
            i32::from(self.moved(p, q))
        }
    }

    /// Whether the motion of blocks `p` and `q` differs enough to filter between them.
    fn moved(&self, p: Beside, q: Beside) -> bool {
        let [mp, mq] = [p, q].map(|b| self.motion.get(b.x4, b.y4));
        let [sp, sq] = [p, q].map(|b| self.slice(b));
        let same_slice = match (sp, sq) {
            (Some(a), Some(b)) => std::ptr::eq(a, b),
            _ => false,
        };
        // Most blocks move as those beside them.
        if mp == mq && same_slice {
            return false;
        }
        let side = |m: Motion, slice: Option<&SliceInfo>| match slice {
            Some(slice) => references(&m, &slice.refs),
            None => ([None; 2], m.mv),
        };
        motion_differs(side(mp, sp), side(mq, sq))
    }
}

impl Deblock<'_> {
    /// Filters every edge of `pic`, a row of coding tree blocks after another.
    #[cfg(test)]
    pub(crate) fn run(&mut self, pic: &mut Current) {
        for row in 0..self.lay.ctbs_high {
            self.row(pic, row);
        }
    }

    /// Filters the edges in row `row` of coding tree blocks of `pic`, its top ones among them:
    /// what filtering every vertical one and then every horizontal one gives.
    pub(crate) fn row(&mut self, pic: &mut Current, row: usize) {
        let blocks = 1usize << (self.lay.ctb_log2 - 2);
        let lines = row * blocks..((row + 1) * blocks).min(pic.cells.height);
        // The size of a picture is a whole number of 8x8 blocks, on whose grid edges lie. Eight
        // lines at a time, so that they are still in the processor's nearest cache for the
        // second edges: those change nothing below their third line, which the vertical edges of
        // the lines after read.
        for y4 in lines.step_by(2) {
            self.line(pic, y4, Edge::Vertical);
            self.line(pic, y4, Edge::Horizontal);
        }
    }

    /// Filters the edges that run as `edge` says of the 8x8 blocks from line `y4` of 4x4 blocks
    /// on: their left ones, or their top ones.
    fn line(&mut self, pic: &mut Current, y4: usize, edge: Edge) {
        let Current {
            cells,
            motion,
            planes,
            ctb_slice,
            slices,
            bit_depth,
            ..
        } = pic;
        let blocks = Blocks {
            lay: self.lay,
            motion,
            ctb_slice,
            slices,
        };
        let (first, second) = (cells.row(y4), cells.row(y4 + 1));
        let (flag, transform) = match edge {
            Edge::Vertical => (Cell::LEFT, Cell::LEFT_TRANSFORM),
            Edge::Horizontal => (Cell::TOP, Cell::TOP_TRANSFORM),
        };
        let above = match edge {
            Edge::Horizontal if y4 > 0 => cells.row(y4 - 1),
            _ => &[],
        };
        let pairs = first.as_chunks::<2>().0.iter().zip(second.as_chunks().0);
        for (x4, (&[q0, right], &[below, _])) in (0usize..).step_by(2).zip(pairs) {
            // The blocks on the Q side of the edge's two segments, and those on the P side.
            let (q1, step) = match edge {
                Edge::Vertical => (below, [0, 1]),
                Edge::Horizontal => (right, [1, 0]),
            };
            if (q0.edges | q1.edges) & flag == 0 {
                continue;
            }
            let ps = match edge {
                Edge::Vertical => [first, second].map(|r| r.get(x4.wrapping_sub(1))),
                Edge::Horizontal => [above.get(x4), above.get(x4 + 1)],
            };
            let ps = ps.map(|p| p.copied().unwrap_or_default());
            let mut strengths = [0; 2];
            let mut sides = [[Beside { cell: q0, x4, y4 }; 2]; 2];
            for (k, (((side, strength), p), q)) in sides
                .iter_mut()
                .zip(&mut strengths)
                .zip(ps)
                .zip([q0, q1])
                .enumerate()
            {
                let (x4, y4) = (x4 + k * step[0], y4 + k * step[1]);
                let (px, py) = match edge {
                    Edge::Vertical => (x4.wrapping_sub(1), y4),
                    Edge::Horizontal => (x4, y4.wrapping_sub(1)),
                };
                let p = Beside {
                    cell: p,
                    x4: px,
                    y4: py,
                };
                let q = Beside { cell: q, x4, y4 };
                *side = [p, q];
                if q.cell.edges & flag != 0 {
                    *strength = blocks.strength(p, q, q.cell.edges & transform != 0);
                }
            }
            if strengths != [0; 2]
                && let Some(slice) = blocks.slice(sides[0][1])
            {
                let on = On {
                    slice,
                    bit_depth: *bit_depth,
                    edge,
                };
                self.edge(planes, on, sides, strengths);
            }
        }
    }

    /// Filters the edge between the blocks `sides`, P's and Q's for each segment, of the
    /// strengths given: luma and, where the edge is on chroma's grid and between intra blocks,
    /// chroma.
    fn edge(
        &mut self,
        planes: &mut [Plane; 3],
        on: On<'_>,
        sides: [[Beside; 2]; 2],
        strengths: [i32; 2],
    ) {
        let (beta_offset, tc_offset) = (on.slice.beta_offset, on.slice.tc_offset);
        if beta_offset != 0 || tc_offset != 0 {
            self.tools.hit(Tool::DeblockOffsets);
        }
        let scale = 1 << (on.bit_depth - 8);
        let tc_of = |q: i32| {
            let tc = TC.get(q.clamp(0, 53) as usize).copied().unwrap_or(0);
            i16::from(tc) * scale
        };
        let mut rules = Rules {
            most: ((1 << on.bit_depth) - 1) as i16,
            ..Rules::default()
        };
        let mut qps = [0; 2];
        let each = rules.beta.iter_mut().zip(&mut rules.tc);
        for ((((b, tc), keep), qp), ([p, q], strength)) in each
            .zip(&mut rules.keep)
            .zip(&mut qps)
            .zip(sides.into_iter().zip(strengths))
        {
            *qp = (i32::from(p.cell.qp) + i32::from(q.cell.qp) + 1) >> 1;
            if strength > 0 {
                *b = beta((*qp + (beta_offset << 1)).clamp(0, 51)) as i16 * scale;
                *tc = tc_of(*qp + 2 * (strength - 1) + (tc_offset << 1));
            }
            *keep = [p, q].map(|b| b.cell.has(Cell::UNFILTERED));
        }
        let [_, Beside { x4, y4, .. }] = sides[0];
        let [luma, cb, cr] = planes;
        let place = |plane: &Plane, unit: usize| Place {
            at: plane.at(x4 * unit, y4 * unit),
            stride: plane.width,
            edge: on.edge,
        };
        let to = place(luma, 4);
        let done = of_either!(&mut luma.samples, d => simd::luma_edge(d, to, &rules));
        for strong in done.into_iter().flatten() {
            self.tools.hit(if strong {
                Tool::DeblockStrong
            } else {
                Tool::DeblockNormal
            });
        }
        // Chroma's grid is 8 of its samples, 16 of luma's, across the edge; along it, its four
        // lines go by the first segment.
        let across = match on.edge {
            Edge::Vertical => x4,
            Edge::Horizontal => y4,
        };
        if strengths[0] != 2 || across % 4 != 0 {
            return;
        }
        self.tools.hit(Tool::DeblockChroma);
        let offsets = [self.pps.pps_cb_qp_offset, self.pps.pps_cr_qp_offset];
        for (plane, offset) in [cb, cr].into_iter().zip(offsets) {
            let tc = tc_of(chroma_qp(qps[0] + i32::from(offset)) + 2 + (tc_offset << 1));
            let to = place(plane, 2);
            of_either!(&mut plane.samples, d => {
                simd::chroma_edge(d, to, tc, rules.keep[0], rules.most);
            });
        }
    }
}

/// What an edge's samples are filtered by besides the blocks beside it.
struct On<'a> {
    /// The slice of the block on its Q side.
    slice: &'a SliceInfo,
    bit_depth: u32,
    edge: Edge,
}

#[cfg(test)]
mod tests;
