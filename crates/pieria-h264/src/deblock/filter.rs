//! The deblocking filter's arithmetic on the samples (ITU-T H.264, 8.7.2.3 and 8.7.2.4), a whole
//! edge at a time: the lines across an edge are lanes of fixed-size arrays, and every lane works
//! out each outcome and keeps the one its strength and thresholds pick, with no branch, so the
//! compiler can do the lanes side by side in vector registers.
//!
//! Samples are held as `i16`: no sum the filter forms leaves −2,048..2,048 at 8 bits, or
//! −8,192..8,192 at 10. Thresholds are given in units of 8 bits and shifted up here for samples
//! of more (8.7.2.2, 8.7.2.3). Clipping to tC uses
//! `max` and `min` rather than `clamp`, whose check that its bounds are in order would stop the
//! compiler vectorizing; tC is never negative.

use crate::sample::Sample;

/// The lines across a luma edge of a macroblock.
pub(crate) const LUMA_LINES: usize = 16;

/// The lines across a chroma edge of a macroblock (4:2:0).
pub(crate) const CHROMA_LINES: usize = 8;

/// What one edge of one component is filtered with, for its `N` lines: α and β (table 8-16),
/// and each line's strength bS and tC0 (table 8-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Thresholds<const N: usize> {
    pub(crate) alpha: i16,
    pub(crate) beta: i16,
    pub(crate) bs: [i16; N],
    pub(crate) tc0: [i16; N],
}

/// Whether a line of samples p1, p0, q0, q1 of strength `bs` is filtered at all (8-468).
#[inline(always)]
fn filters(alpha: i16, beta: i16, bs: i16, (p1, p0, q0, q1): (i16, i16, i16, i16)) -> bool {
    (bs != 0) & ((p0 - q0).abs() < alpha) & ((p1 - p0).abs() < beta) & ((q1 - q0).abs() < beta)
}

/// `Clip1` (5-8, 5-9).
#[inline(always)]
fn clip1<S: Sample>(v: i16) -> i16 {
    v.clamp(0, S::MAX as i16)
}

/// One luma line across an edge, p3 to q3, filtered with strength `bs`, tC0 `tc0` and α and β:
/// whether it is filtered, and p2 to q2 as they come out.
#[inline(always)]
fn luma_line<S: Sample>(
    [a3, a2, a1, a0, b0, b1, b2, b3]: [i16; 8],
    (bs, tc0): (i16, i16),
    (alpha, beta): (i16, i16),
) -> (bool, [i16; 6]) {
    let (tc0, alpha, beta) = (tc0 << S::UP, alpha << S::UP, beta << S::UP);
    let on = filters(alpha, beta, bs, (a1, a0, b0, b1));
    let ap = (a2 - a0).abs() < beta;
    let aq = (b2 - b0).abs() < beta;
    // bS below 4 (8.7.2.3).
    let tc = tc0 + i16::from(ap) + i16::from(aq);
    let delta = ((((b0 - a0) << 2) + (a1 - b1) + 4) >> 3).max(-tc).min(tc);
    let avg = (a0 + b0 + 1) >> 1;
    let n_p0 = clip1::<S>(a0 + delta);
    let n_q0 = clip1::<S>(b0 - delta);
    let n_p1 = if ap {
        a1 + ((a2 + avg - (a1 << 1)) >> 1).max(-tc0).min(tc0)
    } else {
        a1
    };
    let n_q1 = if aq {
        b1 + ((b2 + avg - (b1 << 1)) >> 1).max(-tc0).min(tc0)
    } else {
        b1
    };
    // bS 4 (8.7.2.4).
    let strong = (a0 - b0).abs() < (alpha >> 2) + 2;
    let (sp, sq) = (ap & strong, aq & strong);
    let s_p0 = if sp {
        (a2 + 2 * a1 + 2 * a0 + 2 * b0 + b1 + 4) >> 3
    } else {
        (2 * a1 + a0 + b1 + 2) >> 2
    };
    let s_p1 = if sp { (a2 + a1 + a0 + b0 + 2) >> 2 } else { a1 };
    let s_p2 = if sp {
        (2 * a3 + 3 * a2 + a1 + a0 + b0 + 4) >> 3
    } else {
        a2
    };
    let s_q0 = if sq {
        (a1 + 2 * a0 + 2 * b0 + 2 * b1 + b2 + 4) >> 3
    } else {
        (2 * b1 + b0 + a1 + 2) >> 2
    };
    let s_q1 = if sq { (a0 + b0 + b1 + b2 + 2) >> 2 } else { b1 };
    let s_q2 = if sq {
        (2 * b3 + 3 * b2 + b1 + b0 + a0 + 4) >> 3
    } else {
        b2
    };
    let four = bs == 4;
    let pick = |strong: i16, normal: i16, old: i16| {
        if !on {
            old
        } else if four {
            strong
        } else {
            normal
        }
    };
    (
        on,
        [
            pick(s_p2, a2, a2),
            pick(s_p1, n_p1, a1),
            pick(s_p0, n_p0, a0),
            pick(s_q0, n_q0, b0),
            pick(s_q1, n_q1, b1),
            pick(s_q2, b2, b2),
        ],
    )
}

/// Filters the `N` lines across a luma edge: `v[0]` to `v[7]` hold p3, p2, p1, p0, q0, q1, q2
/// and q3, lane `i` being line `i`. Says whether any line was filtered.
#[inline(always)]
#[cfg(test)]
pub(crate) fn luma<const N: usize>(v: &mut [[i16; N]; 8], t: &Thresholds<N>) -> bool {
    luma_of::<u8, N>(v, t)
}

/// The lines across a luma edge of samples `S`, filtered as `luma` says, with
/// the thresholds `t` in units of 8 bits.
#[inline(always)]
pub(crate) fn luma_of<S: Sample, const N: usize>(v: &mut [[i16; N]; 8], t: &Thresholds<N>) -> bool {
    let mut any = false;
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let lanes = p3
        .iter()
        .zip(p2.iter_mut())
        .zip(p1.iter_mut())
        .zip(p0.iter_mut())
        .zip(q0.iter_mut())
        .zip(q1.iter_mut())
        .zip(q2.iter_mut())
        .zip(q3.iter())
        .zip(t.bs.iter().zip(&t.tc0));
    for ((((((((&a3, p2), p1), p0), q0), q1), q2), &b3), (&bs, &tc0)) in lanes {
        let line = [a3, *p2, *p1, *p0, *q0, *q1, *q2, b3];
        let (on, [n2, n1, n0, m0, m1, m2]) = luma_line::<S>(line, (bs, tc0), (t.alpha, t.beta));
        any |= on;
        (*p2, *p1, *p0, *q0, *q1, *q2) = (n2, n1, n0, m0, m1, m2);
    }
    any
}

/// Filters one luma line across an edge in place, its samples p3 to q3 in `line`, with the
/// strength and tC0 of `quarter` of the edge `t`: how vertical edges are filtered, a line at a
/// time, as their lines are rows of the plane. Vertical edges now go through the lanes, so this
/// stays for the tests, which check it against the model.
/// Filters one luma line across an edge in place, p3 to q3 in `line`, with strength `bs`, tC0
/// `tc0` and α and β.
pub(crate) fn luma_one<S: Sample>(
    line: &mut [S; 8],
    (bs, tc0): (i16, i16),
    (alpha, beta): (i16, i16),
) {
    let [a3, a2, a1, a0, b0, b1, b2, b3] = line.map(|s| s.int() as i16);
    let (on, out) = luma_line::<S>([a3, a2, a1, a0, b0, b1, b2, b3], (bs, tc0), (alpha, beta));
    if on {
        for (s, v) in line.iter_mut().skip(1).zip(out) {
            *s = S::of(i32::from(v));
        }
    }
}

/// Filters one chroma line across an edge in place, p1 to q1 in `line`, as [`luma_one`].
pub(crate) fn chroma_one<S: Sample>(
    line: &mut [S; 4],
    (bs, tc0): (i16, i16),
    (alpha, beta): (i16, i16),
) {
    let (on, [n0, m0]) = chroma_line::<S>(line.map(|s| s.int() as i16), (bs, tc0), (alpha, beta));
    if on {
        line[1] = S::of(i32::from(n0));
        line[2] = S::of(i32::from(m0));
    }
}

#[cfg(test)]
pub(crate) fn luma_row(line: &mut [u8; 8], t: &Thresholds<LUMA_LINES>, i: usize) {
    let (bs, tc0) = (
        t.bs.get(i).copied().unwrap_or(0),
        t.tc0.get(i).copied().unwrap_or(0),
    );
    let [a3, a2, a1, a0, b0, b1, b2, b3] = line.map(i16::from);
    // Most lines aren't filtered: the four samples nearest the edge tell, before the rest.
    if !filters(t.alpha, t.beta, bs, (a1, a0, b0, b1)) {
        return;
    }
    let (_, out) = luma_line::<u8>(
        [a3, a2, a1, a0, b0, b1, b2, b3],
        (bs, tc0),
        (t.alpha, t.beta),
    );
    for (s, v) in line.iter_mut().skip(1).zip(out) {
        *s = v as u8;
    }
}

/// One chroma line across an edge, p1 to q1, filtered with strength `bs`, tC0 `tc0` and α and
/// β: whether it is filtered, and p0 and q0 as they come out.
#[inline(always)]
fn chroma_line<S: Sample>(
    [a1, a0, b0, b1]: [i16; 4],
    (bs, tc0): (i16, i16),
    (alpha, beta): (i16, i16),
) -> (bool, [i16; 2]) {
    let (tc0, alpha, beta) = (tc0 << S::UP, alpha << S::UP, beta << S::UP);
    let on = filters(alpha, beta, bs, (a1, a0, b0, b1));
    let tc = tc0 + 1;
    let delta = ((((b0 - a0) << 2) + (a1 - b1) + 4) >> 3).max(-tc).min(tc);
    let four = bs == 4;
    let n_p0 = if four {
        (2 * a1 + a0 + b1 + 2) >> 2
    } else {
        clip1::<S>(a0 + delta)
    };
    let n_q0 = if four {
        (2 * b1 + b0 + a1 + 2) >> 2
    } else {
        clip1::<S>(b0 - delta)
    };
    (on, [if on { n_p0 } else { a0 }, if on { n_q0 } else { b0 }])
}

/// Filters the `N` lines across a chroma edge: `v[0]` to `v[3]` hold p1, p0, q0 and q1, lane
/// `i` being line `i`. Says whether any line was filtered.
#[inline(always)]
#[cfg(test)]
pub(crate) fn chroma<const N: usize>(v: &mut [[i16; N]; 4], t: &Thresholds<N>) -> bool {
    chroma_of::<u8, N>(v, t)
}

/// The lines across a chroma edge of samples `S`, filtered as `chroma` says, with
/// the thresholds `t` in units of 8 bits.
#[inline(always)]
pub(crate) fn chroma_of<S: Sample, const N: usize>(
    v: &mut [[i16; N]; 4],
    t: &Thresholds<N>,
) -> bool {
    let mut any = false;
    let [p1, p0, q0, q1] = v;
    let lanes = p1
        .iter()
        .zip(p0.iter_mut())
        .zip(q0.iter_mut())
        .zip(q1.iter())
        .zip(t.bs.iter().zip(&t.tc0));
    for ((((&a1, p0), q0), &b1), (&bs, &tc0)) in lanes {
        let (on, [n0, m0]) = chroma_line::<S>([a1, *p0, *q0, b1], (bs, tc0), (t.alpha, t.beta));
        any |= on;
        (*p0, *q0) = (n0, m0);
    }
    any
}

/// Filters one chroma line across an edge in place, p1 to q1 in `line`, with the strength and
/// tC0 of line `i` of the edge `t`: how vertical edges were filtered before they went through
/// the lanes, kept for the tests, which check it against the model.
#[cfg(test)]
pub(crate) fn chroma_row(line: &mut [u8; 4], t: &Thresholds<CHROMA_LINES>, i: usize) {
    let (bs, tc0) = (
        t.bs.get(i).copied().unwrap_or(0),
        t.tc0.get(i).copied().unwrap_or(0),
    );
    let (on, [n0, m0]) = chroma_line::<u8>(line.map(i16::from), (bs, tc0), (t.alpha, t.beta));
    if on {
        line[1] = n0 as u8;
        line[2] = m0 as u8;
    }
}

#[cfg(test)]
mod tests;
