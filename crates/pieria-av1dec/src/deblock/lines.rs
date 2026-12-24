//! The loop filter's sample filtering (7.14.6) for four places along an edge at once: the
//! samples across the edge are held as lines of four, written so that the compiler makes
//! vector instructions of them. Every filter an edge may need is worked out for all four
//! places where one of them takes it, and each place keeps its own.

use std::array::from_fn;

use super::Strength;
use crate::util::at;

/// A line of samples at one distance from the edge, one for each of the four places, or a
/// mask of them: -1 or 0.
pub(super) type Line = [i16; 4];

/// The lines across an edge: `p6` to `p0`, then `q0` to `q6`. A filter that reads fewer
/// leaves the outer ones alone.
pub(super) type Lines = [Line; 14];

/// Where `q0` is in [`Lines`].
pub(super) const EDGE: usize = 7;

/// How many samples each side of an edge a filter of length `LEN` (4, 6, 8 or 16) reads.
pub(super) const fn reach(len: usize) -> usize {
    match len {
        4 => 2,
        6 => 3,
        8 => 4,
        _ => 7,
    }
}

/// What was used at the places of an edge: the narrow filter at some, a wide one of 8 (or 6
/// for chroma) at some, the one of 16 at some.
pub(super) type Used = [bool; 3];

#[inline(always)]
fn on(a: Line, b: Line, f: impl Fn(i16, i16) -> i16) -> Line {
    from_fn(|i| f(at(&a, i), at(&b, i)))
}

#[inline(always)]
fn far(a: Line, b: Line) -> Line {
    on(a, b, |a, b| (a - b).abs())
}

#[inline(always)]
fn largest<const N: usize>(all: [Line; N]) -> Line {
    all.into_iter()
        .fold([0; 4], |a, b| on(a, b, |a, b| a.max(b)))
}

/// The mask of the places where `a` is at most `most`.
#[inline(always)]
fn within(a: Line, most: i16) -> Line {
    a.map(|a| -i16::from(a <= most))
}

/// `a` where `mask` is set, `b` elsewhere.
#[inline(always)]
fn pick(mask: Line, a: Line, b: Line) -> Line {
    let kept = on(mask, b, |mask, b| !mask & b);
    on(on(mask, a, |mask, a| mask & a), kept, |a, b| a | b)
}

#[inline(always)]
fn any(mask: Line) -> bool {
    mask.iter().fold(0, |all, m| all | m) != 0
}

/// The narrow filter process (7.14.6.3): `p1`, `p0`, `q0` and `q1` filtered, `hev` the places
/// of high edge variance.
#[inline(always)]
pub(super) fn narrow([p1, p0, q0, q1]: [Line; 4], hev: Line, depth: u32) -> [Line; 4] {
    let half = 1i16 << (depth - 1);
    let clamp = |v: i16| v.max(-half).min(half - 1);
    let [ps1, ps0, qs0, qs1] = [p1, p0, q0, q1].map(|l| l.map(|v| v - half));
    let base = on(on(ps1, qs1, |p, q| clamp(p - q)), hev, |v, hev| v & hev);
    let filter = on(base, on(qs0, ps0, |q, p| 3 * (q - p)), |b, v| clamp(b + v));
    let filter1 = filter.map(|v| clamp(v + 4) >> 3);
    let filter2 = filter.map(|v| clamp(v + 3) >> 3);
    let outer = on(filter1, hev, |v, hev| ((v + 1) >> 1) & !hev);
    [
        on(ps1, outer, |v, f| clamp(v + f) + half),
        on(ps0, filter2, |v, f| clamp(v + f) + half),
        on(qs0, filter1, |v, f| clamp(v - f) + half),
        on(qs1, outer, |v, f| clamp(v - f) + half),
    ]
}

/// The wide filter process (7.14.6.4) with `N` samples changed each side of the edge, `TWICE`
/// the neighbours of a sample each side that count twice as it does itself; the taps sum to
/// `1 << log2`. Gives the lines from the outermost before the edge on.
#[inline(always)]
pub(super) fn wide<const N: usize, const TWICE: usize>(lines: &Lines, log2: u32) -> [Line; 12] {
    // Lines past the last one read are held at it.
    let line = |i: usize| at(lines, i.clamp(EDGE - N - 1, EDGE + N));
    let add = |a: Line, b: Line| on(a, b, |a, b| a + b);
    let mut sum = [1 << (log2 - 1); 4];
    let first = EDGE - N;
    for i in 0..=2 * N {
        sum = add(sum, line((first + i).saturating_sub(N)));
    }
    let mut out = [[0; 4]; 12];
    for (i, out) in (first..).zip(out.iter_mut().take(2 * N)) {
        let twice = (i - TWICE..=i + TWICE).fold(sum, |all, j| add(all, line(j)));
        *out = twice.map(|v| v >> log2);
        // The mean of the next sample takes one line in and leaves one out.
        let next = add(sum, line(i + N + 1));
        sum = on(next, line(i.saturating_sub(N)), |a, b| a - b);
    }
    out
}

/// Puts the lines a wide filter gave where `mask` is set.
#[inline(always)]
fn put_wide<const N: usize>(lines: &mut Lines, filtered: &[Line; 12], mask: Line) {
    let inner = lines.iter_mut().skip(EDGE - N).take(2 * N);
    for (line, &filtered) in inner.zip(filtered) {
        *line = pick(mask, filtered, *line);
    }
}

/// The sample filtering process at four places of an edge, with filters of up to `LEN`
/// samples (4, 6 for chroma, 8 or 16).
#[inline(always)]
pub(super) fn filter<const LEN: usize>(lines: &mut Lines, s: &Strength, depth: u32) -> Used {
    let up = depth - 8;
    let [limit, blimit, thresh, one] = [s.limit, s.blimit, s.thresh, 1].map(|v| (v << up) as i16);
    let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = *lines;
    let inner = largest([far(p1, p0), far(q1, q0)]);
    let mut rough = inner;
    let mut from_edge = inner;
    if LEN >= 6 {
        rough = largest([rough, far(p2, p1), far(q2, q1)]);
        from_edge = largest([from_edge, far(p2, p0), far(q2, q0)]);
    }
    if LEN >= 8 {
        rough = largest([rough, far(p3, p2), far(q3, q2)]);
        from_edge = largest([from_edge, far(p3, p0), far(q3, q0)]);
    }
    let step = on(far(p0, q0), far(p1, q1), |a, b| a * 2 + b / 2);
    let both = |a: Line, b: Line| on(a, b, |a, b| a & b);
    let filtered = both(within(rough, limit), within(step, blimit));
    if !any(filtered) {
        return [false; 3];
    }
    let flat = if LEN >= 6 {
        both(filtered, within(from_edge, one))
    } else {
        [0; 4]
    };
    let flat2 = if LEN == 16 && any(flat) {
        let outer = [
            far(p4, p0),
            far(p5, p0),
            far(p6, p0),
            far(q4, q0),
            far(q5, q0),
            far(q6, q0),
        ];
        both(flat, within(largest(outer), one))
    } else {
        [0; 4]
    };
    let before = *lines;
    let small = on(filtered, flat, |all, flat| all & !flat);
    if any(small) {
        let hev = within(inner, thresh).map(|m| !m);
        let four = narrow([p1, p0, q0, q1], hev, depth);
        let places = lines.iter_mut().skip(EDGE - 2);
        for (line, four) in places.zip(four) {
            *line = pick(small, four, *line);
        }
    }
    let middle = on(flat, flat2, |flat, flat2| flat & !flat2);
    if any(middle) {
        if LEN == 6 {
            put_wide::<2>(lines, &wide::<2, 1>(&before, 3), middle);
        } else {
            put_wide::<3>(lines, &wide::<3, 0>(&before, 3), middle);
        }
    }
    if any(flat2) {
        put_wide::<6>(lines, &wide::<6, 1>(&before, 4), flat2);
    }
    [any(small), any(middle), any(flat2)]
}
