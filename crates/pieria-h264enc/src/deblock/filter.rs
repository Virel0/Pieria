//! The deblocking filter's arithmetic (ITU-T H.264, 8.7.2.3 and 8.7.2.4) on an edge at once:
//! each place across it is an array of all its lines' samples, and every line works out each
//! outcome and keeps the one its strength and thresholds pick, without a branch, so that the
//! compiler does the lines side by side.

/// What an edge of `N` lines is filtered with: α and β (table 8-16), and each line's strength
/// and tC0 (table 8-17).
#[derive(Debug, Clone, Copy)]
pub(super) struct Thresholds<const N: usize> {
    pub(super) alpha: i16,
    pub(super) beta: i16,
    pub(super) bs: [i16; N],
    pub(super) tc0: [i16; N],
}

/// `v` held to ±`by`, which isn't negative.
#[inline(always)]
fn within(v: i16, by: i16) -> i16 {
    v.max(-by).min(by)
}

#[inline(always)]
fn clip(v: i16) -> i16 {
    v.clamp(0, 255)
}

/// `a` where `on`, else `b`.
#[inline(always)]
fn pick(on: bool, a: i16, b: i16) -> i16 {
    if on { a } else { b }
}

/// Filters a luma edge's samples p3 to p0 and q0 to q3; whether any line is filtered.
#[inline(never)]
pub(super) fn luma<const N: usize>(v: &mut [[i16; N]; 8], t: &Thresholds<N>) -> bool {
    let [v3, v2, v1, v0, w0, w1, w2, w3] = v;
    let mut any = 0;
    let ends = v3.iter().zip(w3.iter());
    let p = v2.iter_mut().zip(v1).zip(v0);
    let q = w0.iter_mut().zip(w1).zip(w2);
    let edge = t.bs.iter().zip(&t.tc0);
    for ((((&p3, &q3), ((p2, p1), p0)), ((q0, q1), q2)), (&bs, &tc0)) in
        ends.zip(p).zip(q).zip(edge)
    {
        let (a2, a1, a0, b0, b1, b2) = (*p2, *p1, *p0, *q0, *q1, *q2);
        let on = (bs != 0)
            & ((a0 - b0).abs() < t.alpha)
            & ((a1 - a0).abs() < t.beta)
            & ((b1 - b0).abs() < t.beta);
        let (ap, aq) = ((a2 - a0).abs() < t.beta, (b2 - b0).abs() < t.beta);
        // Strengths 1 to 3 (8.7.2.3).
        let tc = tc0 + i16::from(ap) + i16::from(aq);
        let delta = within((4 * (b0 - a0) + (a1 - b1) + 4) >> 3, tc);
        let mean = (a0 + b0 + 1) >> 1;
        let n1 = a1 + pick(ap, within((a2 + mean - 2 * a1) >> 1, tc0), 0);
        let m1 = b1 + pick(aq, within((b2 + mean - 2 * b1) >> 1, tc0), 0);
        // Strength 4 (8.7.2.4).
        let near = (a0 - b0).abs() < (t.alpha >> 2) + 2;
        let (ap, aq) = (ap & near, aq & near);
        let s0 = pick(
            ap,
            (a2 + 2 * a1 + 2 * a0 + 2 * b0 + b1 + 4) >> 3,
            (2 * a1 + a0 + b1 + 2) >> 2,
        );
        let r0 = pick(
            aq,
            (b2 + 2 * b1 + 2 * b0 + 2 * a0 + a1 + 4) >> 3,
            (2 * b1 + b0 + a1 + 2) >> 2,
        );
        let s1 = pick(ap, (a2 + a1 + a0 + b0 + 2) >> 2, a1);
        let r1 = pick(aq, (b2 + b1 + b0 + a0 + 2) >> 2, b1);
        let s2 = pick(ap, (2 * p3 + 3 * a2 + a1 + a0 + b0 + 4) >> 3, a2);
        let r2 = pick(aq, (2 * q3 + 3 * b2 + b1 + b0 + a0 + 4) >> 3, b2);
        let four = bs == 4;
        *p2 = pick(on & four, s2, a2);
        *p1 = pick(on, pick(four, s1, n1), a1);
        *p0 = pick(on, pick(four, s0, clip(a0 + delta)), a0);
        *q0 = pick(on, pick(four, r0, clip(b0 - delta)), b0);
        *q1 = pick(on, pick(four, r1, m1), b1);
        *q2 = pick(on & four, r2, b2);
        any |= i16::from(on);
    }
    any != 0
}

/// Filters a chroma edge's samples p1, p0, q0 and q1.
#[inline(never)]
pub(super) fn chroma<const N: usize>(v: &mut [[i16; N]; 4], t: &Thresholds<N>) {
    let [p1, p0, q0, q1] = v;
    let samples = p1.iter().zip(p0).zip(q0).zip(q1.iter());
    let edge = t.bs.iter().zip(&t.tc0);
    for ((((&a1, p0), q0), &b1), (&bs, &tc0)) in samples.zip(edge) {
        let (a0, b0) = (*p0, *q0);
        let on = (bs != 0)
            & ((a0 - b0).abs() < t.alpha)
            & ((a1 - a0).abs() < t.beta)
            & ((b1 - b0).abs() < t.beta);
        let delta = within((4 * (b0 - a0) + (a1 - b1) + 4) >> 3, tc0 + 1);
        let four = bs == 4;
        let a = pick(four, (2 * a1 + a0 + b1 + 2) >> 2, clip(a0 + delta));
        let b = pick(four, (2 * b1 + b0 + a1 + 2) >> 2, clip(b0 - delta));
        *p0 = pick(on, a, a0);
        *q0 = pick(on, b, b0);
    }
}
