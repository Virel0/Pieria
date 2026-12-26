//! Intra prediction (ITU-T H.264, 8.3): 4x4 and 8x8 luma blocks, 16x16 luma, and 4:2:0 chroma,
//! each from the samples around the block as they are before deblocking.

/// Which neighbouring samples a block may predict from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Edges {
    pub(crate) left: bool,
    pub(crate) top: bool,
    pub(crate) top_right: bool,
    pub(crate) top_left: bool,
}

/// The samples around an NxN block: `top[x]` is p[x, −1] for x to `T` − 1, `left[y]` p[−1, y]
/// and `corner` p[−1, −1]. Those that aren't there hold anything and are never read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around<const T: usize, const N: usize> {
    pub(crate) top: [u8; T],
    pub(crate) left: [u8; N],
    pub(crate) corner: u8,
    pub(crate) edges: Edges,
}

/// The mean of `a`, twice `b` and `c`.
#[inline(always)]
fn three(a: u8, b: u8, c: u8) -> u8 {
    ((u16::from(a) + 2 * u16::from(b) + u16::from(c) + 2) >> 2) as u8
}

/// The mean of `a` and `b`.
#[inline(always)]
fn two(a: u8, b: u8) -> u8 {
    ((u16::from(a) + u16::from(b) + 1) >> 1) as u8
}

/// The longest line the directional modes read off: 3N + 2 for N = 8.
const LINE: usize = 26;

/// Vertical, horizontal and DC prediction's numbers for 4x4 and 8x8 blocks; 3 to 8 are the
/// directional ones, in the order of table 8-2: down-left, down-right, vertical-right,
/// horizontal-down, vertical-left, horizontal-up.
pub(crate) const VERTICAL: u8 = 0;
pub(crate) const HORIZONTAL: u8 = 1;
pub(crate) const DC: u8 = 2;

/// Whether `Intra4x4PredMode` or `Intra8x8PredMode` `mode` reads only samples that are there.
pub(crate) fn allowed(mode: u8, e: Edges) -> bool {
    match mode {
        VERTICAL | 3 | 7 => e.top,
        HORIZONTAL | 8 => e.left,
        DC => true,
        _ => e.top && e.left && e.top_left,
    }
}

/// What the modes of one 4x4 or 8x8 block are made from, worked out once for all of them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Modes<const T: usize, const N: usize> {
    p: Around<T, N>,
    /// The rounded means of neighbours along the line that runs up the left side, through the
    /// corner and along the top: `means2[k]` of places `k` and `k + 1`, `means3[k]` of `k − 1`,
    /// twice `k` and `k + 1`. Place `N` is the corner.
    means2: [u8; LINE],
    means3: [u8; LINE],
}

impl<const T: usize, const N: usize> Modes<T, N> {
    /// The modes from the samples `p`, whose top right ones are p[N − 1, −1]'s where they
    /// aren't there (8.3.1.2).
    pub(crate) fn new(p: Around<T, N>) -> Self {
        let mut line = [0u8; LINE + 1];
        let (side, rest) = line.split_at_mut(N);
        for (l, &v) in side.iter_mut().rev().zip(&p.left) {
            *l = v;
        }
        let last = p.top.last().copied().unwrap_or(0);
        if let [corner, rest @ ..] = rest
            && let Some((top, past)) = rest.split_first_chunk_mut::<T>()
        {
            (*corner, *top) = (p.corner, p.top);
            past.fill(last);
        }
        let (mut means2, mut means3) = ([0; LINE], [0; LINE]);
        for (w, m) in line.windows(2).zip(means2.iter_mut()) {
            if let [a, b] = *w {
                *m = two(a, b);
            }
        }
        for (w, m) in line.windows(3).zip(means3.iter_mut().skip(1)) {
            if let [a, b, c] = *w {
                *m = three(a, b, c);
            }
        }
        Self { p, means2, means3 }
    }

    /// The block `mode` predicts.
    pub(crate) fn predict(&self, mode: u8) -> [[u8; N]; N] {
        match mode {
            VERTICAL => [self.p.top.first_chunk::<N>().copied().unwrap_or([0; N]); N],
            HORIZONTAL => self.p.left.map(|v| [v; N]),
            DC => {
                let top = self.p.top.first_chunk::<N>().copied().unwrap_or([0; N]);
                [[dc(&top, &self.p.left, self.p.edges); N]; N]
            }
            _ => self.directional(mode),
        }
    }

    /// The directional modes (8.3.1.2.4 to 8.3.1.2.9, 8.3.2.2.5 to 8.3.2.2.10). Each clause's
    /// formula is an entry of the means chosen by one sum of x and y, so that every line is a
    /// part of one that is longer, a place or two on from the line before.
    fn directional(&self, mode: u8) -> [[u8; N]; N] {
        let three = |k: usize| self.means3.get(k).copied().unwrap_or(0);
        let part = |line: &[u8; LINE], from: usize| {
            let part = line.get(from..).and_then(<[u8]>::first_chunk::<N>);
            part.copied().unwrap_or([0; N])
        };
        // Where a line of vertical-right turns from the left side to the top.
        let turn = N / 2 - 1;
        match mode {
            // Down-left: along the top.
            3 => std::array::from_fn(|y| part(&self.means3, N + 2 + y)),
            // Down-right: along the whole line.
            4 => std::array::from_fn(|y| part(&self.means3, N - y)),
            // Vertical-right: by turns two lines, each up every other place of the left side.
            5 => {
                let line = |odd: usize, along: &[u8; LINE]| -> [u8; LINE] {
                    std::array::from_fn(|k| match k.checked_sub(turn) {
                        Some(x) => along.get(N + x).copied().unwrap_or(0),
                        None => three(N + 1 - odd + 2 * k - 2 * turn),
                    })
                };
                let lines = [line(0, &self.means2), line(1, &self.means3)];
                let [even, odd] = &lines;
                std::array::from_fn(|y| part(if y % 2 == 0 { even } else { odd }, turn - y / 2))
            }
            // Horizontal-down: up the left side with both means by turns, then along the top.
            6 => {
                let mut line = [0; LINE];
                let means = self.means2.iter().zip(self.means3.iter().skip(1));
                for (pair, (&a, &b)) in line.as_chunks_mut().0.iter_mut().zip(means).take(N) {
                    *pair = [a, b];
                }
                let top = self.means3.iter().skip(N + 1);
                let rest = line.iter_mut().skip(2 * N).zip(top);
                rest.for_each(|(to, &from)| *to = from);
                std::array::from_fn(|y| part(&line, 2 * (N - 1 - y)))
            }
            // Vertical-left: by turns two lines along the top.
            7 => std::array::from_fn(|y| match y % 2 {
                0 => part(&self.means2, N + 1 + y / 2),
                _ => part(&self.means3, N + 2 + y / 2),
            }),
            // Horizontal-up: down the left side with both means by turns, then its last sample.
            _ => {
                let [.., before, last] = self.p.left.as_slice() else {
                    return [[0; N]; N];
                };
                let mut line = [*last; LINE];
                let means = self.means2.iter().zip(&self.means3).take(N - 1).rev();
                for (pair, (&a, &b)) in line.as_chunks_mut().0.iter_mut().zip(means) {
                    *pair = [a, b];
                }
                // Below the last sample there is none but itself.
                if let Some(end) = line.get_mut(2 * N - 3) {
                    *end = self::three(*before, *last, *last);
                }
                std::array::from_fn(|y| part(&line, 2 * y))
            }
        }
    }
}

/// The DC of the samples above and left as far as they're there (8.3.1.2.3 and on).
fn dc(top: &[u8], left: &[u8], edges: Edges) -> u8 {
    let n = top.len() as u32;
    let shift = n.trailing_zeros();
    let sum = |s: &[u8]| s.iter().map(|&v| u32::from(v)).sum::<u32>();
    let v = match (edges.top, edges.left) {
        (true, true) => (sum(top) + sum(left) + n) >> (shift + 1),
        (false, true) => (sum(left) + n / 2) >> shift,
        (true, false) => (sum(top) + n / 2) >> shift,
        (false, false) => 128,
    };
    v as u8
}

/// The samples around an 8x8 block filtered, as its prediction takes them (8.3.2.2.1).
pub(crate) fn filtered(p: &Around<16, 8>) -> Around<16, 8> {
    let mut out = *p;
    let e = p.edges;
    let [t0, t1, ..] = p.top;
    let [l0, l1, ..] = p.left;
    let ends = |line: &[u8], out: &mut [u8]| {
        for (w, out) in line.windows(3).zip(out.iter_mut().skip(1)) {
            if let [a, b, c] = *w {
                *out = three(a, b, c);
            }
        }
        if let (Some(&[a, b]), Some(out)) = (line.last_chunk::<2>(), out.last_mut()) {
            *out = three(a, b, b);
        }
    };
    ends(&p.top, &mut out.top);
    ends(&p.left, &mut out.left);
    let first = |v: u8, next: u8| {
        if e.top_left {
            three(p.corner, v, next)
        } else {
            three(v, v, next)
        }
    };
    if let Some(t) = out.top.first_mut() {
        *t = first(t0, t1);
    }
    if let Some(l) = out.left.first_mut() {
        *l = first(l0, l1);
    }
    out.corner = match (e.top, e.left) {
        (true, true) => three(t0, p.corner, l0),
        (true, false) => three(p.corner, p.corner, t0),
        (false, true) => three(p.corner, p.corner, l0),
        (false, false) => p.corner,
    };
    out
}

/// Whether a 16x16 or chroma prediction of these kinds, numbered as `Intra16x16PredMode` is
/// (vertical, horizontal, DC, plane), reads only samples that are there.
pub(crate) fn square_allowed(mode: u8, e: Edges) -> bool {
    match mode {
        0 => e.top,
        1 => e.left,
        2 => true,
        _ => e.top && e.left && e.top_left,
    }
}

/// A whole luma macroblock predicted with `Intra16x16PredMode` `mode` (8.3.3).
pub(crate) fn luma_16x16(p: &Around<16, 16>, mode: u8) -> [[u8; 16]; 16] {
    match mode {
        0 => [p.top; 16],
        1 => p.left.map(|v| [v; 16]),
        2 => [[dc(&p.top, &p.left, p.edges); 16]; 16],
        _ => plane(p),
    }
}

/// A chroma component's 8x8 block predicted (8.3.4) with `mode` numbered as
/// `Intra16x16PredMode` is; [`chroma_number`] gives `intra_chroma_pred_mode`.
pub(crate) fn chroma_8x8(p: &Around<8, 8>, mode: u8) -> [[u8; 8]; 8] {
    match mode {
        0 => [p.top; 8],
        1 => p.left.map(|v| [v; 8]),
        2 => chroma_dc(p),
        _ => plane(p),
    }
}

/// `intra_chroma_pred_mode` of a mode numbered as `Intra16x16PredMode` is: DC, horizontal,
/// vertical, plane.
pub(crate) fn chroma_number(mode: u8) -> u8 {
    match mode {
        0 => 2,
        2 => 0,
        _ => mode,
    }
}

/// Chroma DC prediction (8.3.4.1 to 8.3.4.3): each 4x4 block from the samples above or left of
/// it, which it prefers depending on where it lies.
fn chroma_dc(p: &Around<8, 8>) -> [[u8; 8]; 8] {
    let ([t0, t1], [l0, l1]) = (halves(p.top), halves(p.left));
    let e = p.edges;
    let only = |top: bool, t: &[u8; 4], l: &[u8; 4]| {
        // The top alone, or the left alone, where it is there; else the other.
        let edges = Edges {
            top: e.top && (top || !e.left),
            left: e.left && (!top || !e.top),
            ..e
        };
        dc(t, l, edges)
    };
    let (a, b) = (dc(&t0, &l0, e), only(true, &t1, &l0));
    let (c, d) = (only(false, &t0, &l1), dc(&t1, &l1, e));
    let (upper, lower) = ([a, a, a, a, b, b, b, b], [c, c, c, c, d, d, d, d]);
    [upper, upper, upper, upper, lower, lower, lower, lower]
}

/// Eight samples as two fours.
fn halves([a, b, c, d, e, f, g, h]: [u8; 8]) -> [[u8; 4]; 2] {
    [[a, b, c, d], [e, f, g, h]]
}

/// Plane prediction of a 16x16 luma block (8.3.3.4) or 8x8 chroma block (8.3.4.4).
fn plane<const N: usize>(p: &Around<N, N>) -> [[u8; N]; N] {
    let half = N / 2;
    let slope = |side: &[u8; N]| -> i32 {
        let at = |i: usize| side.get(i).map_or(0, |&v| i32::from(v));
        let mut sum = 0;
        for i in 0..half {
            let before = match (half - 1).checked_sub(i + 1) {
                Some(k) => at(k),
                None => i32::from(p.corner),
            };
            sum += (i as i32 + 1) * (at(half + i) - before);
        }
        if N == 16 {
            (5 * sum + 32) >> 6
        } else {
            (34 * sum + 32) >> 6
        }
    };
    let (b, c) = (slope(&p.top), slope(&p.left));
    let last = |s: &[u8; N]| s.last().map_or(0, |&v| i32::from(v));
    let a = 16 * (last(&p.left) + last(&p.top));
    let centre = half as i32 - 1;
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            let v = a + b * (x as i32 - centre) + c * (y as i32 - centre) + 16;
            (v >> 5).clamp(0, 255) as u8
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample at (`x`, `y`) of a directional `mode` by the formula of its clause.
    fn sample<const T: usize, const N: usize>(
        m: &Modes<T, N>,
        mode: u8,
        (x, y): (usize, usize),
    ) -> u8 {
        let (two, three) = (|k: usize| m.means2[k], |k: usize| m.means3[k]);
        let even = |v: usize| v.is_multiple_of(2);
        let n = N;
        match mode {
            3 => three(n + 2 + x + y),
            4 => three(n + x - y),
            // By 2x − y.
            5 if 2 * x >= y && even(y) => two(n + x - y / 2),
            5 if 2 * x + 1 >= y && !even(y) => three(n + x - y / 2),
            5 => three(n + 1 + 2 * x - y),
            // By 2y − x.
            6 if 2 * y >= x && even(x) => two(n - 1 - (y - x / 2)),
            6 if 2 * y + 1 >= x && !even(x) => three(n + x / 2 - y),
            6 => three(n - 1 + x - 2 * y),
            7 if even(y) => two(n + 1 + x + y / 2),
            7 => three(n + 2 + x + y / 2),
            // By x + 2y.
            _ => match (x + 2 * y).cmp(&(2 * n - 3)) {
                std::cmp::Ordering::Greater => m.p.left[n - 1],
                std::cmp::Ordering::Equal => {
                    self::three(m.p.left[n - 2], m.p.left[n - 1], m.p.left[n - 1])
                }
                _ if even(x) => two(n - 2 - (y + x / 2)),
                _ => three(n - 2 - (y + x / 2)),
            },
        }
    }

    #[test]
    fn directional_modes_are_as_their_clauses_have_them() {
        fn all<const T: usize, const N: usize>(seed: usize) {
            let noise = |n: usize| ((n + 1) * (seed + 3) * 7919 % 251) as u8;
            let modes = Modes::new(Around::<T, N> {
                top: std::array::from_fn(noise),
                left: std::array::from_fn(|n| noise(n + 40)),
                corner: noise(90),
                edges: Edges::default(),
            });
            for mode in 3..9 {
                let block = modes.predict(mode);
                for (x, y) in (0..N).flat_map(|y| (0..N).map(move |x| (x, y))) {
                    let wanted = sample(&modes, mode, (x, y));
                    assert_eq!(block[y][x], wanted, "{N}: {mode} at {x}, {y}");
                }
            }
        }
        for seed in 0..20 {
            all::<8, 4>(seed);
            all::<16, 8>(seed);
        }
    }
}
