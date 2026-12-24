//! The deblocking filter's work on samples (ITU-T H.265, 8.7.2.5.3 to 8.7.2.5.8): an edge of
//! eight luma lines, in two segments of four that are decided for apart, and one of four chroma
//! lines. This is the plain Rust [`crate::simd`]'s vector code is compared with.

use crate::plane::Sample;

/// Which way an edge runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Vertical,
    Horizontal,
}

/// Where an edge lies in a plane's samples: its first sample on the Q side is at `at`, and lines
/// are `stride` apart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) at: usize,
    pub(crate) stride: usize,
    pub(crate) edge: Edge,
}

/// How to filter an edge.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Rules {
    /// β and tC of each segment. A segment whose β is 0 is left alone.
    pub(crate) beta: [i16; 2],
    pub(crate) tc: [i16; 2],
    /// Whether each segment's P and Q sides stay as they are.
    pub(crate) keep: [[bool; 2]; 2],
    /// The largest sample value.
    pub(crate) most: i16,
}

/// Filters both segments of the luma edge at `to` of `data`. Says of each whether the strong
/// filter ran, or nothing if it was left alone.
pub(crate) fn luma<S: Sample>(data: &mut [S], to: Place, rules: &Rules) -> [Option<bool>; 2] {
    let along = match to.edge {
        Edge::Vertical => 4 * to.stride,
        Edge::Horizontal => 4,
    };
    let (
        Rules {
            beta,
            tc,
            keep,
            most,
        },
        mut at,
    ) = (*rules, to.at);
    let mut done = [None; 2];
    for (done, ((beta, tc), keep)) in done.iter_mut().zip(beta.into_iter().zip(tc).zip(keep)) {
        *done = segment(data, at, to.stride, to.edge, [beta, tc, most], keep);
        at += along;
    }
    done
}

/// Decides how to filter a luma edge's four lines and filters them (8.7.2.5.3, 8.7.2.5.4,
/// 8.7.2.5.6 and 8.7.2.5.7): the first Q sample is at `at` of `data`; β, tC and the largest
/// sample value; `keep` says which of the P and Q sides stay as they are.
fn segment<S: Sample>(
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

/// Filters four lines of a chroma edge (8.7.2.5.8).
pub(crate) fn chroma<S: Sample>(
    data: &mut [S],
    Place { at, stride, edge }: Place,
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
