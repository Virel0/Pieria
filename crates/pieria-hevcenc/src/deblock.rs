//! The deblocking filter (ITU-T H.265, 8.7.2), a row of coding tree blocks at a time: the edges
//! between columns of samples first, then those between lines, and last the row's upper edge
//! once the row above has had its own.

use crate::cu::{Cell, Motion};
use crate::mvpred::Lists;
use crate::plane::{Plane, Strip};
use crate::row::Row;
use crate::sample::Sample;
use crate::tables::{TC, beta, chroma_qp};

/// `bS` (8.7.2.4) of the edge between the cells `p` and `q`, which is one of transform or
/// prediction blocks.
fn strength(lists: &Lists, p: &Cell, q: &Cell) -> u8 {
    if p.intra.is_some() || q.intra.is_some() {
        return 2;
    }
    if p.coded || q.coded {
        return 1;
    }
    u8::from(moves_apart(lists, &p.motion, &q.motion))
}

/// Whether two blocks' motion differs by a whole sample or in the pictures used.
fn moves_apart(lists: &Lists, a: &Motion, b: &Motion) -> bool {
    // Each block's vectors with the order counts of the pictures they point into.
    let of = |m: &Motion| {
        let mut out = [None; 2];
        let used = (0..2).filter(|&l| m.uses(l));
        for (to, l) in out.iter_mut().zip(used) {
            *to = lists.refs.get(l).copied().zip(m.mv.get(l).copied());
        }
        out
    };
    let far = |a: [i16; 2], b: [i16; 2]| {
        (i32::from(a[0]) - i32::from(b[0])).abs() >= 4
            || (i32::from(a[1]) - i32::from(b[1])).abs() >= 4
    };
    match (of(a), of(b)) {
        ([Some((ra, va)), None], [Some((rb, vb)), None]) => ra != rb || far(va, vb),
        ([Some((ra0, va0)), Some((ra1, va1))], [Some((rb0, vb0)), Some((rb1, vb1))]) => {
            if ra0 != ra1 {
                if ra0 == rb0 && ra1 == rb1 {
                    far(va0, vb0) || far(va1, vb1)
                } else if ra0 == rb1 && ra1 == rb0 {
                    far(va0, vb1) || far(va1, vb0)
                } else {
                    true
                }
            } else if rb0 != ra0 || rb1 != ra0 {
                true
            } else {
                (far(va0, vb0) || far(va1, vb1)) && (far(va0, vb1) || far(va1, vb0))
            }
        }
        _ => true,
    }
}

/// What an edge of 8 luma samples is filtered with.
#[derive(Debug, Clone, Copy)]
struct Edge {
    /// `bS`.
    strength: u8,
    /// The mean of the two sides' luma quantisers, `QpY`.
    qp: i32,
    /// The samples' bits.
    depth: u32,
}

impl Edge {
    /// The edge between cells `p` and `q` where the block of `q` starts `at` samples along,
    /// if it is filtered.
    fn new(lists: &Lists, p: &Cell, q: &Cell, at: usize, depth: u32) -> Option<Self> {
        if !p.there() || !q.there() || !at.is_multiple_of(1usize << q.log2.min(5)) {
            return None;
        }
        let strength = strength(lists, p, q);
        (strength > 0).then_some(Self {
            strength,
            qp: ((i32::from(p.qp) + i32::from(q.qp) + 1) >> 1) - 6 * (depth as i32 - 8),
            depth,
        })
    }

    /// Filters four lines of luma across the edge (8.7.2.5.3, 8.7.2.5.6 and 8.7.2.5.7):
    /// each line three samples before the edge, then four after.
    fn luma(&self, s: &mut [[i32; 8]; 4]) {
        let scale = self.depth - 8;
        let beta = beta(self.qp.clamp(0, 51)) << scale;
        let q = (self.qp + 2 * (i32::from(self.strength) - 1)).clamp(0, 53);
        let tc = i32::from(TC.get(q as usize).copied().unwrap_or(0)) << scale;
        let second = |l: &[i32; 8]| {
            (
                (l[1] - 2 * l[2] + l[3]).abs(),
                (l[6] - 2 * l[5] + l[4]).abs(),
            )
        };
        let [(dp0, dq0), (dp3, dq3)] = [second(&s[0]), second(&s[3])];
        if dp0 + dq0 + dp3 + dq3 >= beta {
            return;
        }
        let strong = |l: &[i32; 8], d: i32| {
            2 * d < beta >> 2
                && (l[0] - l[3]).abs() + (l[4] - l[7]).abs() < beta >> 3
                && (l[3] - l[4]).abs() < (5 * tc + 1) >> 1
        };
        let both = strong(&s[0], dp0 + dq0) && strong(&s[3], dp3 + dq3);
        let side = (beta + (beta >> 1)) >> 3;
        let (p_too, q_too) = (dp0 + dp3 < side, dq0 + dq3 < side);
        let most = (1 << self.depth) - 1;
        for l in s.iter_mut() {
            let [p3, p2, p1, p0, q0, q1, q2, q3] = *l;
            if both {
                let near = |v: i32, to: i32| to.clamp(v - 2 * tc, v + 2 * tc);
                *l = [
                    p3,
                    near(p2, (2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3),
                    near(p1, (p2 + p1 + p0 + q0 + 2) >> 2),
                    near(p0, (p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3),
                    near(q0, (p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3),
                    near(q1, (p0 + q0 + q1 + q2 + 2) >> 2),
                    near(q2, (p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3),
                    q3,
                ];
                continue;
            }
            let delta = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
            if delta.abs() >= tc * 10 {
                continue;
            }
            let delta = delta.clamp(-tc, tc);
            l[3] = (p0 + delta).clamp(0, most);
            l[4] = (q0 - delta).clamp(0, most);
            let half = tc >> 1;
            if p_too {
                let d = ((((p2 + p0 + 1) >> 1) - p1 + delta) >> 1).clamp(-half, half);
                l[2] = (p1 + d).clamp(0, most);
            }
            if q_too {
                let d = ((((q2 + q0 + 1) >> 1) - q1 - delta) >> 1).clamp(-half, half);
                l[5] = (q1 + d).clamp(0, most);
            }
        }
    }

    /// Filters a line of chroma across the edge (8.7.2.5.5 and 8.7.2.5.8): two samples before
    /// it and two after.
    fn chroma(&self, [p1, p0, q0, q1]: [i32; 4]) -> [i32; 4] {
        let q = (chroma_qp(self.qp) + 2).clamp(0, 53);
        let tc = i32::from(TC.get(q as usize).copied().unwrap_or(0)) << (self.depth - 8);
        let delta = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
        let most = (1 << self.depth) - 1;
        [
            p1,
            (p0 + delta).clamp(0, most),
            (q0 - delta).clamp(0, most),
            q1,
        ]
    }
}

/// Filters the edge between columns of samples at `x` of `lines`, four of luma or of chroma.
fn across<T: Sample>(lines: &mut [&mut [T]], x: usize, luma: bool, edge: &Edge) {
    if luma {
        let mut s = [[0i32; 8]; 4];
        for (to, line) in s.iter_mut().zip(lines.iter()) {
            for (t, &v) in to.iter_mut().zip(line.get(x - 4..).unwrap_or_default()) {
                *t = v.into();
            }
        }
        edge.luma(&mut s);
        for (from, line) in s.iter().zip(lines.iter_mut()) {
            for (&f, t) in from.iter().zip(line.get_mut(x - 4..).unwrap_or_default()) {
                *t = T::of(f);
            }
        }
        return;
    }
    for line in lines.iter_mut() {
        if let Some([p1, p0, q0, q1]) = line.get_mut(x - 2..x + 2) {
            let out = edge.chroma([*p1, *p0, *q0, *q1].map(Into::into));
            [*p1, *p0, *q0, *q1] = out.map(T::of);
        }
    }
}

/// Filters the edge between lines of samples before the fifth of `lines` (luma's eight) or
/// the third (chroma's four), over the four samples from `x`.
fn along<T: Sample>(lines: &mut [&mut [T]], x: usize, luma: bool, edge: &Edge) {
    if luma {
        let mut s = [[0i32; 8]; 4];
        for (k, line) in lines.iter().enumerate() {
            for (to, &v) in s.iter_mut().zip(line.get(x..).unwrap_or_default()) {
                if let Some(t) = to.get_mut(k) {
                    *t = v.into();
                }
            }
        }
        edge.luma(&mut s);
        for (k, line) in lines.iter_mut().enumerate() {
            for (from, t) in s.iter().zip(line.get_mut(x..).unwrap_or_default()) {
                *t = T::of(from.get(k).copied().unwrap_or(0));
            }
        }
        return;
    }
    for i in x..x + 4 {
        let mut s = [0i32; 4];
        for (t, line) in s.iter_mut().zip(lines.iter()) {
            *t = line.get(i).copied().map_or(0, Into::into);
        }
        let out = edge.chroma(s);
        for (f, line) in out.iter().zip(lines.iter_mut()) {
            if let Some(t) = line.get_mut(i) {
                *t = T::of(*f);
            }
        }
    }
}

/// `count` lines of `plane` from line `from` on, to write to.
fn lines_of<T: Sample>(plane: &mut Plane<T>, from: usize, count: usize) -> Vec<&mut [T]> {
    let stride = plane.stride;
    plane
        .data
        .chunks_exact_mut(stride)
        .skip(from)
        .take(count)
        .collect()
}

/// Filters the edges inside `row`: between its columns of samples, then between its lines
/// but for its first.
pub(crate) fn within<T: Sample>(row: &mut Row<T>, lists: &Lists) {
    let shape = std::sync::Arc::clone(&row.shape);
    let [wide, high] = shape.coded;
    let top = row.top();
    let bottom = (top + (1 << shape.ctu_log2)).min(high);
    for y in (top..bottom).step_by(8) {
        for x in (8..wide).step_by(8) {
            let (xi, yi) = (x as isize, y as isize);
            let (p, q) = (row.cell(xi - 1, yi), row.cell(xi, yi));
            let Some(edge) = Edge::new(lists, &p, &q, x, shape.depth) else {
                continue;
            };
            let [luma, cb, cr] = &mut row.strip.planes;
            for half in 0..2 {
                let mut lines = lines_of(luma, y - top + 1 + 4 * half, 4);
                across(&mut lines, Strip::<T>::pad(0) + x, true, &edge);
            }
            if edge.strength == 2 && x.is_multiple_of(16) {
                for plane in [cb, cr] {
                    let mut lines = lines_of(plane, (y - top) / 2 + 1, 4);
                    across(&mut lines, Strip::<T>::pad(1) + x / 2, false, &edge);
                }
            }
        }
    }
    for y in (top + 8..bottom).step_by(8) {
        for x in (0..wide).step_by(8) {
            let (xi, yi) = (x as isize, y as isize);
            let (p, q) = (row.cell(xi, yi - 1), row.cell(xi, yi));
            let Some(edge) = Edge::new(lists, &p, &q, y, shape.depth) else {
                continue;
            };
            let [luma, cb, cr] = &mut row.strip.planes;
            let mut lines = lines_of(luma, y - top + 1 - 4, 8);
            for half in 0..2 {
                along(&mut lines, Strip::<T>::pad(0) + x + 4 * half, true, &edge);
            }
            if edge.strength == 2 && y.is_multiple_of(16) {
                for plane in [cb, cr] {
                    let mut lines = lines_of(plane, (y - top) / 2 + 1 - 2, 4);
                    along(&mut lines, Strip::<T>::pad(1) + x / 2, false, &edge);
                }
            }
        }
    }
}

/// Filters the edge between `row`'s first line and the last of `above`, the row before it.
pub(crate) fn between<T: Sample>(above: &mut Strip<T>, row: &mut Row<T>, lists: &Lists) {
    let shape = std::sync::Arc::clone(&row.shape);
    let y = row.top();
    let ctu = 1usize << shape.ctu_log2;
    for x in (0..shape.coded[0]).step_by(8) {
        let (xi, yi) = (x as isize, y as isize);
        let (p, q) = (row.cell(xi, yi - 1), row.cell(xi, yi));
        let Some(edge) = Edge::new(lists, &p, &q, y, shape.depth) else {
            continue;
        };
        let planes = above.planes.iter_mut().zip(&mut row.strip.planes);
        for (c, (before, after)) in planes.enumerate() {
            if c > 0 && (edge.strength != 2 || !y.is_multiple_of(16)) {
                break;
            }
            let (high, reach) = if c == 0 { (ctu, 4) } else { (ctu / 2, 2) };
            let mut lines = lines_of(before, high + 1 - reach, reach);
            lines.extend(lines_of(after, 1, reach));
            if c == 0 {
                for half in 0..2 {
                    along(&mut lines, Strip::<T>::pad(0) + x + 4 * half, true, &edge);
                }
            } else {
                along(&mut lines, Strip::<T>::pad(c) + x / 2, false, &edge);
            }
        }
    }
}
