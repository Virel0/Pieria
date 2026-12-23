//! The deblocking filter (ITU-T H.265, 8.7.2): every vertical edge of the picture, then every
//! horizontal one, on the 8x8 sample grid, from the edges, modes, motion and QPs the blocks
//! left as they were decoded.

use pieria_headers::hevc::Pps;

use crate::layout::Layout;
use crate::picture::{Cell, Current, Motion, RefEntry};
use crate::plane::Plane;
use crate::slice::chroma_qp;
use crate::tools::{Tool, Tools};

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

/// Which way an edge runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Vertical,
    Horizontal,
}

/// The four samples each side of an edge on one line across it, nearest first.
struct Line {
    p: [i32; 4],
    q: [i32; 4],
}

/// A place on an edge and the direction across it, to read and write the samples there.
#[derive(Clone, Copy)]
struct Across {
    x: usize,
    y: usize,
    edge: Edge,
}

impl Across {
    /// Where the sample `i` from the edge is on line `k`: `i` from 0 on the Q side, below 0 on
    /// the P side.
    #[inline]
    fn at(self, i: isize, k: usize) -> (usize, usize) {
        match self.edge {
            Edge::Vertical => ((self.x as isize + i) as usize, self.y + k),
            Edge::Horizontal => (self.x + k, (self.y as isize + i) as usize),
        }
    }

    #[inline]
    fn line(self, plane: &Plane, k: usize) -> Line {
        let get = |i: isize| {
            let (x, y) = self.at(i, k);
            i32::from(plane.get(x, y))
        };
        Line {
            p: [get(-1), get(-2), get(-3), get(-4)],
            q: [get(0), get(1), get(2), get(3)],
        }
    }

    #[inline]
    fn put(self, plane: &mut Plane, i: isize, k: usize, v: i32) {
        let (x, y) = self.at(i, k);
        plane.set(x, y, v as u16);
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

impl Deblock<'_> {
    /// Filters `pic`: its vertical edges, then its horizontal ones.
    pub(crate) fn run(&mut self, pic: &mut Current) {
        for edge in [Edge::Vertical, Edge::Horizontal] {
            for y4 in 0..pic.cells.height {
                for x4 in 0..pic.cells.width {
                    let (x, y) = (x4 * 4, y4 * 4);
                    let (flag, transform, on_grid, px, py) = match edge {
                        Edge::Vertical => (
                            Cell::LEFT,
                            Cell::LEFT_TRANSFORM,
                            x % 8 == 0,
                            x.wrapping_sub(1),
                            y,
                        ),
                        Edge::Horizontal => (
                            Cell::TOP,
                            Cell::TOP_TRANSFORM,
                            y % 8 == 0,
                            x,
                            y.wrapping_sub(1),
                        ),
                    };
                    let cell = pic.cell(x, y);
                    if !on_grid || cell.edges & flag == 0 {
                        continue;
                    }
                    let strength =
                        self.strength(pic, [px, py], [x, y], cell.edges & transform != 0);
                    if strength > 0 {
                        self.segment(pic, Across { x, y, edge }, [px, py], strength);
                    }
                }
            }
        }
    }

    /// The boundary filtering strength between the blocks at luma samples `p` and `q` (8.7.2.4).
    fn strength(&self, pic: &Current, p: [usize; 2], q: [usize; 2], transform: bool) -> i32 {
        let (cp, cq) = (pic.cell(p[0], p[1]), pic.cell(q[0], q[1]));
        if cp.has(Cell::INTRA) || cq.has(Cell::INTRA) {
            return 2;
        }
        if transform && (cp.has(Cell::CODED) || cq.has(Cell::CODED)) {
            return 1;
        }
        let side = |at: [usize; 2]| {
            let m = pic.motion_at(at[0], at[1]);
            match pic.slice_of(self.lay.ctb_at(at[0], at[1])) {
                Some(slice) => references(&m, &slice.refs),
                None => ([None; 2], m.mv),
            }
        };
        i32::from(motion_differs(side(p), side(q)))
    }

    /// Filters the four lines of an edge from `at`, luma and, where the edge is on chroma's
    /// grid and between intra blocks, chroma.
    fn segment(&mut self, pic: &mut Current, at: Across, p: [usize; 2], strength: i32) {
        let (cp, cq) = (pic.cell(p[0], p[1]), pic.cell(at.x, at.y));
        let Some(slice) = pic.slice_of(self.lay.ctb_at(at.x, at.y)) else {
            return;
        };
        let (beta_offset, tc_offset) = (slice.beta_offset, slice.tc_offset);
        if beta_offset != 0 || tc_offset != 0 {
            self.tools.hit(Tool::DeblockOffsets);
        }
        let qp = (i32::from(cp.qp) + i32::from(cq.qp) + 1) >> 1;
        let scale = 1 << (pic.bit_depth - 8);
        let tc_of =
            |q: i32| i32::from(TC.get(q.clamp(0, 53) as usize).copied().unwrap_or(0)) * scale;
        let keep = [cp.has(Cell::UNFILTERED), cq.has(Cell::UNFILTERED)];
        let most = (1 << pic.bit_depth) - 1;
        let beta = beta((qp + (beta_offset << 1)).clamp(0, 51)) * scale;
        let tc = tc_of(qp + 2 * (strength - 1) + (tc_offset << 1));
        let [luma, cb, cr] = &mut pic.planes;
        match luma_segment(luma, at, beta, tc, keep, most) {
            Some(true) => self.tools.hit(Tool::DeblockStrong),
            Some(false) => self.tools.hit(Tool::DeblockNormal),
            None => {}
        }
        // Chroma's grid is 8 of its samples: 16 of luma's across the edge, 8 along it.
        let (across, along) = match at.edge {
            Edge::Vertical => (at.x, at.y),
            Edge::Horizontal => (at.y, at.x),
        };
        if strength != 2 || across % 16 != 0 || along % 8 != 0 {
            return;
        }
        self.tools.hit(Tool::DeblockChroma);
        let half = Across {
            x: at.x / 2,
            y: at.y / 2,
            edge: at.edge,
        };
        let offsets = [self.pps.pps_cb_qp_offset, self.pps.pps_cr_qp_offset];
        for (plane, offset) in [cb, cr].into_iter().zip(offsets) {
            let tc = tc_of(chroma_qp(qp + i32::from(offset)) + 2 + (tc_offset << 1));
            for k in 0..4 {
                let l = half.line(plane, k);
                let delta = ((((l.q[0] - l.p[0]) << 2) + l.p[1] - l.q[1] + 4) >> 3).clamp(-tc, tc);
                if !keep[0] {
                    half.put(plane, -1, k, (l.p[0] + delta).clamp(0, most));
                }
                if !keep[1] {
                    half.put(plane, 0, k, (l.q[0] - delta).clamp(0, most));
                }
            }
        }
    }
}

/// Decides how to filter a luma edge's four lines and filters them (8.7.2.5.3, 8.7.2.5.4,
/// 8.7.2.5.6 and 8.7.2.5.7); `keep` says which of the P and Q sides stay as they are. Says
/// whether the strong filter ran, or nothing if the edge was left alone.
fn luma_segment(
    plane: &mut Plane,
    at: Across,
    beta: i32,
    tc: i32,
    keep: [bool; 2],
    most: i32,
) -> Option<bool> {
    let (l0, l3) = (at.line(plane, 0), at.line(plane, 3));
    let second = |s: &[i32; 4]| (s[2] - 2 * s[1] + s[0]).abs();
    let (dp0, dp3, dq0, dq3) = (second(&l0.p), second(&l3.p), second(&l0.q), second(&l3.q));
    let (dpq0, dpq3) = (dp0 + dq0, dp3 + dq3);
    if dpq0 + dpq3 >= beta {
        return None;
    }
    let flat = |l: &Line, dpq: i32| {
        dpq < beta >> 2
            && (l.p[3] - l.p[0]).abs() + (l.q[0] - l.q[3]).abs() < beta >> 3
            && (l.p[0] - l.q[0]).abs() < (5 * tc + 1) >> 1
    };
    let strong = flat(&l0, 2 * dpq0) && flat(&l3, 2 * dpq3);
    let side = (beta + (beta >> 1)) >> 3;
    let (dep, deq) = (dp0 + dp3 < side, dq0 + dq3 < side);
    for k in 0..4 {
        let Line { p, q } = at.line(plane, k);
        let mut put = |i: isize, v: i32| {
            let kept = if i < 0 { keep[0] } else { keep[1] };
            if !kept {
                at.put(plane, i, k, v);
            }
        };
        if strong {
            let c = |v: i32, s: i32| v.clamp(s - 2 * tc, s + 2 * tc);
            put(
                -1,
                c(
                    (p[2] + 2 * p[1] + 2 * p[0] + 2 * q[0] + q[1] + 4) >> 3,
                    p[0],
                ),
            );
            put(-2, c((p[2] + p[1] + p[0] + q[0] + 2) >> 2, p[1]));
            put(
                -3,
                c((2 * p[3] + 3 * p[2] + p[1] + p[0] + q[0] + 4) >> 3, p[2]),
            );
            put(
                0,
                c(
                    (p[1] + 2 * p[0] + 2 * q[0] + 2 * q[1] + q[2] + 4) >> 3,
                    q[0],
                ),
            );
            put(1, c((p[0] + q[0] + q[1] + q[2] + 2) >> 2, q[1]));
            put(
                2,
                c((p[0] + q[0] + q[1] + 3 * q[2] + 2 * q[3] + 4) >> 3, q[2]),
            );
            continue;
        }
        let delta = (9 * (q[0] - p[0]) - 3 * (q[1] - p[1]) + 8) >> 4;
        if delta.abs() >= tc * 10 {
            continue;
        }
        let delta = delta.clamp(-tc, tc);
        put(-1, (p[0] + delta).clamp(0, most));
        put(0, (q[0] - delta).clamp(0, most));
        let half = tc >> 1;
        if dep {
            let d = ((((p[2] + p[0] + 1) >> 1) - p[1] + delta) >> 1).clamp(-half, half);
            put(-2, (p[1] + d).clamp(0, most));
        }
        if deq {
            let d = ((((q[2] + q[0] + 1) >> 1) - q[1] - delta) >> 1).clamp(-half, half);
            put(1, (q[1] + d).clamp(0, most));
        }
    }
    Some(strong)
}

#[cfg(test)]
mod tests;
