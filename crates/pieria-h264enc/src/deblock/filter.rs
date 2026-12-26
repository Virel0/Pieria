//! The deblocking filter's arithmetic (ITU-T H.264, 8.7.2.3 and 8.7.2.4) on an edge at once, in
//! plain Rust: each place across it is an array of all its lines' samples, and every line works
//! out each outcome and keeps the one its strength and thresholds pick, without a branch, so
//! that the compiler does the lines side by side.

/// What an edge's sixteen lines are filtered with: α and β (table 8-16), each line's tC0 (table
/// 8-17), −1 for a line of strength 0, which stays as it is, and whether all are of strength 4.
/// An edge of chroma has the eight lines of Cb, then those of Cr.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) alpha: u8,
    pub(crate) beta: u8,
    pub(crate) tc0: [i8; 16],
    pub(crate) strong: bool,
}

/// `v` held to ±`by`, which isn't negative.
#[inline(always)]
fn within(v: i16, by: i16) -> i16 {
    v.max(-by).min(by)
}

/// `a` where `on`, else `b`.
#[inline(always)]
fn pick(on: bool, a: i16, b: i16) -> i16 {
    if on { a } else { b }
}

/// `lines` with lines and columns changed over.
#[inline(always)]
fn turned<const W: usize, const H: usize>(lines: &[[u8; W]; H]) -> [[u8; H]; W] {
    let mut out = [[0; H]; W];
    for (y, line) in lines.iter().enumerate() {
        for (out, &s) in out.iter_mut().zip(line) {
            if let Some(out) = out.get_mut(y) {
                *out = s;
            }
        }
    }
    out
}

/// [`luma_down_twin`] for lines that lie across a vertical edge.
pub(crate) fn luma_across_twin(lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    let mut v = turned(lines);
    let any = luma_down_twin(&mut v, e);
    *lines = turned(&v);
    any
}

/// [`chroma_down_twin`] for lines that lie across a vertical edge.
pub(crate) fn chroma_across_twin(lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    let mut v = turned(lines);
    let any = chroma_down_twin(&mut v, e);
    *lines = turned(&v);
    any
}

/// Filters a luma edge's samples p3 to p0 and q0 to q3; whether any line is filtered.
pub(crate) fn luma_down_twin(lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    let mut v = lines.map(|line| line.map(i16::from));
    let [v3, v2, v1, v0, w0, w1, w2, w3] = &mut v;
    let (alpha, beta) = (i16::from(e.alpha), i16::from(e.beta));
    let mut any = false;
    let ends = v3.iter().zip(w3.iter());
    let p = v2.iter_mut().zip(v1).zip(v0);
    let q = w0.iter_mut().zip(w1).zip(w2);
    for ((((&p3, &q3), ((p2, p1), p0)), ((q0, q1), q2)), &tc0) in ends.zip(p).zip(q).zip(&e.tc0) {
        let (a2, a1, a0, b0, b1, b2) = (*p2, *p1, *p0, *q0, *q1, *q2);
        let on = (tc0 >= 0)
            & ((a0 - b0).abs() < alpha)
            & ((a1 - a0).abs() < beta)
            & ((b1 - b0).abs() < beta);
        let tc0 = i16::from(tc0);
        let (ap, aq) = ((a2 - a0).abs() < beta, (b2 - b0).abs() < beta);
        // Strengths 1 to 3 (8.7.2.3).
        let tc = tc0 + i16::from(ap) + i16::from(aq);
        let delta = within((4 * (b0 - a0) + (a1 - b1) + 4) >> 3, tc);
        let mean = (a0 + b0 + 1) >> 1;
        let n1 = a1 + pick(ap, within((a2 + mean - 2 * a1) >> 1, tc0), 0);
        let m1 = b1 + pick(aq, within((b2 + mean - 2 * b1) >> 1, tc0), 0);
        // Strength 4 (8.7.2.4).
        let near = (a0 - b0).abs() < (alpha >> 2) + 2;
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
        *p2 = pick(on & e.strong, s2, a2);
        *p1 = pick(on, pick(e.strong, s1, n1), a1);
        *p0 = pick(on, pick(e.strong, s0, (a0 + delta).clamp(0, 255)), a0);
        *q0 = pick(on, pick(e.strong, r0, (b0 - delta).clamp(0, 255)), b0);
        *q1 = pick(on, pick(e.strong, r1, m1), b1);
        *q2 = pick(on & e.strong, r2, b2);
        any |= on;
    }
    *lines = v.map(|line| line.map(|v| v as u8));
    any
}

/// Filters a chroma edge's samples p1, p0, q0 and q1; whether any line is filtered.
pub(crate) fn chroma_down_twin(lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    let mut v = lines.map(|line| line.map(i16::from));
    let [p1, p0, q0, q1] = &mut v;
    let (alpha, beta) = (i16::from(e.alpha), i16::from(e.beta));
    let mut any = false;
    let samples = p1.iter().zip(p0).zip(q0).zip(q1.iter());
    for ((((&a1, p0), q0), &b1), &tc0) in samples.zip(&e.tc0) {
        let (a0, b0) = (*p0, *q0);
        let on = (tc0 >= 0)
            & ((a0 - b0).abs() < alpha)
            & ((a1 - a0).abs() < beta)
            & ((b1 - b0).abs() < beta);
        let delta = within((4 * (b0 - a0) + (a1 - b1) + 4) >> 3, i16::from(tc0) + 1);
        let a = pick(
            e.strong,
            (2 * a1 + a0 + b1 + 2) >> 2,
            (a0 + delta).clamp(0, 255),
        );
        let b = pick(
            e.strong,
            (2 * b1 + b0 + a1 + 2) >> 2,
            (b0 - delta).clamp(0, 255),
        );
        *p0 = pick(on, a, a0);
        *q0 = pick(on, b, b0);
        any |= on;
    }
    *lines = v.map(|line| line.map(|v| v as u8));
    any
}
