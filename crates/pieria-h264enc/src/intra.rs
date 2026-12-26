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
        let along = std::iter::once(p.corner).chain(p.top);
        for (l, v) in rest.iter_mut().zip(along.chain(std::iter::repeat(last))) {
            *l = v;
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

    /// The directional modes (8.3.1.2.4 to 8.3.1.2.9, 8.3.2.2.5 to 8.3.2.2.10): each clause's
    /// formula is an entry of the means chosen by one sum of x and y.
    fn directional(&self, mode: u8) -> [[u8; N]; N] {
        let two = |k: usize| self.means2.get(k).copied().unwrap_or(0);
        let three = |k: usize| self.means3.get(k).copied().unwrap_or(0);
        let even = |v: usize| v.is_multiple_of(2);
        let n = N;
        let at = |x: usize, y: usize| match mode {
            // Down-left: along the top by x + y.
            3 => three(n + 2 + x + y),
            // Down-right: along the whole line by x − y.
            4 => three(n + x - y),
            // Vertical-right, by 2x − y.
            5 if 2 * x >= y && even(y) => two(n + x - y / 2),
            5 if 2 * x + 1 >= y && !even(y) => three(n + x - y / 2),
            5 => three(n + 1 + 2 * x - y),
            // Horizontal-down, by 2y − x.
            6 if 2 * y >= x && even(x) => two(n - 1 - (y - x / 2)),
            6 if 2 * y + 1 >= x && !even(x) => three(n + x / 2 - y),
            6 => three(n - 1 + x - 2 * y),
            // Vertical-left, by 2x + y.
            7 if even(y) => two(n + 1 + x + y / 2),
            7 => three(n + 2 + x + y / 2),
            // Horizontal-up: down the left side, then its last sample.
            _ => {
                let i = y + x / 2;
                let last = self.p.left.last().copied().unwrap_or(0);
                if x + 2 * y > 2 * n - 3 {
                    last
                } else if x + 2 * y == 2 * n - 3 {
                    let before = self.p.left.get(n - 2).copied().unwrap_or(0);
                    self::three(before, last, last)
                } else if even(x) {
                    two(n - 2 - i)
                } else {
                    three(n - 2 - i)
                }
            }
        };
        std::array::from_fn(|y| std::array::from_fn(|x| at(x, y)))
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
