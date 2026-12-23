//! The deblocking filter (ITU-T H.265, 8.7.2): every vertical edge of a row of coding tree
//! blocks, then every horizontal one, on the 8x8 sample grid, from the edges, modes, motion and
//! QPs the blocks left as they were decoded. Row after row this gives what every vertical edge
//! of the picture, then every horizontal one gives: a horizontal edge changes three lines each
//! side of it, so none reaches a line whose vertical edges aren't filtered yet, or another
//! horizontal edge's samples.

use pieria_headers::hevc::Pps;

use crate::layout::Layout;
use crate::picture::{Cell, Current, Motion, RefEntry};
use crate::plane::{Plane, Sample, of_either};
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

/// The first line of a stretch of an edge, at its first sample on the Q side.
#[derive(Clone, Copy)]
struct Across {
    x: usize,
    y: usize,
    edge: Edge,
}

/// Four lines across an edge: for each sample from the farthest on the P side to the farthest
/// on the Q side, its value on each line. `N` is 8 for luma, 4 for chroma. The filters' sums fit
/// 16 bits: with samples of 10 bits, none passes 12 times 1023 and a rounding.
type Lanes<const N: usize> = [[i16; 4]; N];

/// Reads the four lines across the edge whose first Q sample is at `at` of `data`, lines of the
/// plane `stride` apart; None where they aren't all there.
#[inline(always)]
fn read<S: Sample, const N: usize>(
    data: &[S],
    at: usize,
    stride: usize,
    edge: Edge,
) -> Option<Lanes<N>> {
    let mut lanes = [[0; 4]; N];
    match edge {
        Edge::Vertical => {
            let mut rows = data.get(at.checked_sub(N / 2)?..)?.chunks(stride);
            let mut lines = [[0; N]; 4];
            for line in &mut lines {
                *line = rows.next()?.first_chunk::<N>()?.map(Sample::short);
            }
            let [a, b, c, d] = lines;
            for ((((lane, a), b), c), d) in lanes.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                *lane = [a, b, c, d];
            }
        }
        Edge::Horizontal => {
            let mut rows = data.get(at.checked_sub(N / 2 * stride)?..)?.chunks(stride);
            for lane in &mut lanes {
                *lane = rows.next()?.first_chunk::<4>()?.map(Sample::short);
            }
        }
    }
    Some(lanes)
}

/// Writes back what [`read`] read, changed.
#[inline(always)]
fn write<S: Sample, const N: usize>(
    data: &mut [S],
    at: usize,
    stride: usize,
    edge: Edge,
    lanes: &Lanes<N>,
) {
    let start = match edge {
        Edge::Vertical => at.wrapping_sub(N / 2),
        Edge::Horizontal => at.wrapping_sub(N / 2 * stride),
    };
    let rows = data.get_mut(start..).unwrap_or_default().chunks_mut(stride);
    match edge {
        Edge::Vertical => {
            for (k, row) in rows.take(4).enumerate() {
                for (s, lane) in row.iter_mut().zip(lanes) {
                    *s = S::from_short(lane.get(k).copied().unwrap_or(0));
                }
            }
        }
        Edge::Horizontal => {
            for (row, lane) in rows.zip(lanes) {
                for (s, &v) in row.iter_mut().zip(lane) {
                    *s = S::from_short(v);
                }
            }
        }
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
    /// Filters every edge of `pic`, a row of coding tree blocks after another.
    #[cfg(test)]
    pub(crate) fn run(&mut self, pic: &mut Current) {
        for row in 0..self.lay.ctbs_high {
            self.row(pic, row);
        }
    }

    /// Filters the edges in row `row` of coding tree blocks of `pic`: the vertical ones, then
    /// the horizontal ones, the row's top edges among them.
    pub(crate) fn row(&mut self, pic: &mut Current, row: usize) {
        let blocks = 1usize << (self.lay.ctb_log2 - 2);
        let lines = row * blocks..((row + 1) * blocks).min(pic.cells.height);
        for (edge, flag, transform) in [
            (Edge::Vertical, Cell::LEFT, Cell::LEFT_TRANSFORM),
            (Edge::Horizontal, Cell::TOP, Cell::TOP_TRANSFORM),
        ] {
            let (step_x, step_y) = match edge {
                Edge::Vertical => (2, 1),
                Edge::Horizontal => (1, 2),
            };
            for y4 in lines.clone().step_by(step_y) {
                for x4 in (0..pic.cells.width).step_by(step_x) {
                    let cell = pic.cells.get(x4, y4);
                    if cell.edges & flag == 0 {
                        continue;
                    }
                    let (x, y) = (x4 * 4, y4 * 4);
                    let p = match edge {
                        Edge::Vertical => [x.wrapping_sub(1), y],
                        Edge::Horizontal => [x, y.wrapping_sub(1)],
                    };
                    let strength = self.strength(pic, p, [x, y], cell.edges & transform != 0);
                    if strength > 0 {
                        self.segment(pic, Across { x, y, edge }, p, strength);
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
            let (at, stride) = (plane.at(half.x, half.y), plane.width);
            of_either!(&mut plane.samples, d => {
                chroma_lines(d, at, stride, half.edge, tc as i16, keep, most as i16);
            });
        }
    }
}

/// Filters four lines of a chroma edge (8.7.2.5.8).
fn chroma_lines<S: Sample>(
    data: &mut [S],
    at: usize,
    stride: usize,
    edge: Edge,
    tc: i16,
    keep: [bool; 2],
    most: i16,
) {
    let Some(mut lanes) = read::<S, 4>(data, at, stride, edge) else {
        return;
    };
    let [p1, p0, q0, q1] = &mut lanes;
    for (((p1, p0), q0), q1) in p1.iter().zip(p0).zip(q0).zip(q1) {
        let delta = ((((*q0 - *p0) << 2) + p1 - *q1 + 4) >> 3).clamp(-tc, tc);
        if !keep[0] {
            *p0 = (*p0 + delta).clamp(0, most);
        }
        if !keep[1] {
            *q0 = (*q0 - delta).clamp(0, most);
        }
    }
    write(data, at, stride, edge, &lanes);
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
    let (start, stride) = (plane.at(at.x, at.y), plane.width);
    of_either!(&mut plane.samples, d => {
        luma_lines(d, start, stride, at.edge, [beta, tc, most].map(|v| v as i16), keep)
    })
}

/// [`luma_segment`] on the plane's samples: the edge's first Q sample is at `at` of `data`, and
/// `limits` are β, tC and the largest sample value.
fn luma_lines<S: Sample>(
    data: &mut [S],
    at: usize,
    stride: usize,
    edge: Edge,
    [beta, tc, most]: [i16; 3],
    keep: [bool; 2],
) -> Option<bool> {
    let mut lanes = read::<S, 8>(data, at, stride, edge)?;
    // The first and last lines decide for all four.
    let [p3, p2, p1, p0, q0, q1, q2, q3] = lanes.map(|[first, _, _, last]| [first, last]);
    let second = |a: [i16; 2], b: [i16; 2], c: [i16; 2]| {
        [
            (a[0] - 2 * b[0] + c[0]).abs(),
            (a[1] - 2 * b[1] + c[1]).abs(),
        ]
    };
    let (dp, dq) = (second(p2, p1, p0), second(q2, q1, q0));
    let across = [dp[0] + dq[0], dp[1] + dq[1]];
    if across[0] + across[1] >= beta {
        return None;
    }
    let flat = |across: i16, [p3, p0, q0, q3]: [i16; 4]| {
        2 * across < beta >> 2
            && (p3 - p0).abs() + (q0 - q3).abs() < beta >> 3
            && (p0 - q0).abs() < (5 * tc + 1) >> 1
    };
    let strong = flat(across[0], [p3[0], p0[0], q0[0], q3[0]])
        && flat(across[1], [p3[1], p0[1], q0[1], q3[1]]);
    let before = lanes;
    if strong {
        strong_filter(&mut lanes, tc);
    } else {
        let side = (beta + (beta >> 1)) >> 3;
        normal_filter(
            &mut lanes,
            tc,
            [dp[0] + dp[1] < side, dq[0] + dq[1] < side],
            most,
        );
    }
    let sides = lanes.chunks_mut(4).zip(before.chunks(4));
    for ((side, old), _) in sides.zip(keep).filter(|&(_, keep)| keep) {
        side.copy_from_slice(old);
    }
    write(data, at, stride, edge, &lanes);
    Some(strong)
}

/// The strong filter (8-389 to 8-394) on four lines.
#[inline(always)]
fn strong_filter(lanes: &mut Lanes<8>, tc: i16) {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = lanes;
    let near = |new: i16, old: i16| new.clamp(old - 2 * tc, old + 2 * tc);
    let ps = p3.iter().zip(p2).zip(p1).zip(p0);
    let qs = q0.iter_mut().zip(q1).zip(q2).zip(&*q3);
    for ((((p3, p2), p1), p0), (((q0, q1), q2), q3)) in ps.zip(qs) {
        let [a, b, c, d, e, f] = [*p2, *p1, *p0, *q0, *q1, *q2];
        *p0 = near((a + 2 * b + 2 * c + 2 * d + e + 4) >> 3, c);
        *p1 = near((a + b + c + d + 2) >> 2, b);
        *p2 = near((2 * p3 + 3 * a + b + c + d + 4) >> 3, a);
        *q0 = near((b + 2 * c + 2 * d + 2 * e + f + 4) >> 3, d);
        *q1 = near((c + d + e + f + 2) >> 2, e);
        *q2 = near((c + d + e + 3 * f + 2 * q3 + 4) >> 3, f);
    }
}

/// The normal filter (8-396 to 8-404) on four lines; `further` says whether p1 and q1 change
/// too.
#[inline(always)]
fn normal_filter(lanes: &mut Lanes<8>, tc: i16, further: [bool; 2], most: i16) {
    let [_, p2, p1, p0, q0, q1, q2, _] = lanes;
    let half = tc >> 1;
    let ps = p2.iter().zip(p1).zip(p0);
    let qs = q0.iter_mut().zip(q1).zip(&*q2);
    for (((p2, p1), p0), ((q0, q1), q2)) in ps.zip(qs) {
        let delta = (9 * (*q0 - *p0) - 3 * (*q1 - *p1) + 8) >> 4;
        // A line whose step is too large to come from the blocks stays as it is.
        let on = -i16::from(delta.abs() < tc * 10);
        let delta = delta.clamp(-tc, tc);
        let p = ((((p2 + *p0 + 1) >> 1) - *p1 + delta) >> 1).clamp(-half, half);
        let q = ((((q2 + *q0 + 1) >> 1) - *q1 - delta) >> 1).clamp(-half, half);
        *p1 = (*p1 + (p & on & -i16::from(further[0]))).clamp(0, most);
        *q1 = (*q1 + (q & on & -i16::from(further[1]))).clamp(0, most);
        *p0 = (*p0 + (delta & on)).clamp(0, most);
        *q0 = (*q0 - (delta & on)).clamp(0, most);
    }
}

#[cfg(test)]
mod tests;
