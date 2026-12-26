//! Intra prediction (ITU-T H.264, 8.3): 4x4 and 8x8 luma blocks, 16x16 luma, and 4:2:0 chroma.
//! Each predictor reads the neighbouring samples from the picture being decoded, before
//! deblocking, and writes the prediction in the block's place.

use crate::sample::Sample;

/// Which neighbouring samples a block may predict from (8.3.1.2 and on): those left of it,
/// above it, above and right of it, and the one above and left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Edges {
    pub(crate) left: bool,
    pub(crate) top: bool,
    pub(crate) top_right: bool,
    pub(crate) top_left: bool,
}

/// A block of a plane: where its top-left sample is and how far apart rows are.
#[derive(Debug, Clone, Copy)]
pub(crate) struct At {
    pub(crate) offset: usize,
    pub(crate) stride: usize,
}

impl At {
    fn get<S: Sample>(self, plane: &[S], x: isize, y: isize) -> i32 {
        let i = self.offset as isize + y * self.stride as isize + x;
        usize::try_from(i)
            .ok()
            .and_then(|i| plane.get(i))
            .map_or(S::GREY, |&v| v.int())
    }

    /// Writes the NxN block's `rows`: each line taken a stride on from the one before, out
    /// of what is left of the plane, so a line costs one check. A line the plane doesn't hold
    /// whole ends the block, which none of a picture's blocks meets.
    fn write<S: Sample, const N: usize>(self, plane: &mut [S], rows: &[[S; N]; N]) {
        let mut rest = plane.get_mut(self.offset..).unwrap_or_default();
        for row in rows {
            let from = std::mem::take(&mut rest);
            let Some(line) = from.first_chunk_mut::<N>() else {
                return;
            };
            *line = *row;
            rest = from.get_mut(self.stride..).unwrap_or_default();
        }
    }
}

/// An NxN block's samples from `f(x, y)`, each clipped to its bits.
#[inline(always)]
fn block<S: Sample, const N: usize>(f: impl Fn(usize, usize) -> i32) -> [[S; N]; N] {
    std::array::from_fn(|y| std::array::from_fn(|x| S::clip(f(x, y))))
}

/// The samples around an NxN block: `top[x]` is p[x, −1] for x from 0 to 2N − 1, `left[y]`
/// p[−1, y], and `corner` p[−1, −1].
struct Around<const T: usize, const L: usize> {
    top: [i32; T],
    left: [i32; L],
    corner: i32,
}

impl<const T: usize, const L: usize> Around<T, L> {
    /// Reads them, with p[x, −1] for x from N on taken from p[N − 1, −1] where the samples
    /// above and right aren't there (8.3.1.2, 8.3.2.2).
    fn read<S: Sample>(plane: &[S], at: At, edges: Edges) -> Self {
        let n = L as isize;
        let mut top = [S::GREY; T];
        // The line above as one slice where the plane holds all that is read of it, which is
        // every block's but at a plane's very end; else sample by sample.
        let above = at
            .offset
            .checked_sub(at.stride)
            .and_then(|i| plane.get(i..));
        let whole = above.and_then(|row| row.get(..if edges.top_right { T } else { L.min(T) }));
        match whole {
            Some(row) if edges.top && !row.is_empty() => {
                let last = row.last().map_or(S::GREY, |&v| v.int());
                for (x, t) in top.iter_mut().enumerate() {
                    *t = row.get(x).map_or(last, |&v| v.int());
                }
            }
            _ if edges.top => {
                for (x, t) in top.iter_mut().enumerate() {
                    let x = x as isize;
                    *t = if x < n || edges.top_right {
                        at.get(plane, x, -1)
                    } else {
                        at.get(plane, n - 1, -1)
                    };
                }
            }
            _ => {}
        }
        let mut left = [S::GREY; L];
        if edges.left {
            for (y, l) in left.iter_mut().enumerate() {
                let i = (at.offset + y * at.stride).checked_sub(1);
                *l = i.and_then(|i| plane.get(i)).map_or(S::GREY, |&v| v.int());
            }
        }
        let corner = if edges.top_left {
            at.get(plane, -1, -1)
        } else {
            S::GREY
        };
        Self { top, left, corner }
    }

    /// p[x, −1] for x from −1 on.
    fn t(&self, x: isize) -> i32 {
        if x < 0 {
            return self.corner;
        }
        self.top.get(x as usize).copied().unwrap_or(0)
    }

    /// p[−1, y] for y from −1 on.
    fn l(&self, y: isize) -> i32 {
        if y < 0 {
            return self.corner;
        }
        self.left.get(y as usize).copied().unwrap_or(0)
    }
}

/// The directional modes 3 to 8 of 4x4 and 8x8 prediction (8.3.1.2.4 to 8.3.1.2.9 and
/// 8.3.2.2.5 to 8.3.2.2.10), for a block of `n` samples, at (x, y): each sample by its
/// clause's formula, which the tests compare the blocks read off a line ([`line`]) with.
#[cfg(test)]
fn directional<const T: usize, const L: usize>(
    p: &Around<T, L>,
    n: isize,
    mode: u8,
    x: isize,
    y: isize,
) -> i32 {
    let three = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
    let two = |a: i32, b: i32| (a + b + 1) >> 1;
    match mode {
        3 if x == n - 1 && y == n - 1 => (p.t(2 * n - 2) + 3 * p.t(2 * n - 1) + 2) >> 2,
        3 => three(p.t(x + y), p.t(x + y + 1), p.t(x + y + 2)),
        4 if x > y => three(p.t(x - y - 2), p.t(x - y - 1), p.t(x - y)),
        4 if x < y => three(p.l(y - x - 2), p.l(y - x - 1), p.l(y - x)),
        4 => three(p.t(0), p.corner, p.l(0)),
        5 => {
            let z = 2 * x - y;
            let i = x - (y >> 1);
            match z {
                0.. if z % 2 == 0 => two(p.t(i - 1), p.t(i)),
                0.. => three(p.t(i - 2), p.t(i - 1), p.t(i)),
                -1 => three(p.l(0), p.corner, p.t(0)),
                _ => three(p.l(y - 2 * x - 1), p.l(y - 2 * x - 2), p.l(y - 2 * x - 3)),
            }
        }
        6 => {
            let z = 2 * y - x;
            let i = y - (x >> 1);
            match z {
                0.. if z % 2 == 0 => two(p.l(i - 1), p.l(i)),
                0.. => three(p.l(i - 2), p.l(i - 1), p.l(i)),
                -1 => three(p.l(0), p.corner, p.t(0)),
                _ => three(p.t(x - 2 * y - 1), p.t(x - 2 * y - 2), p.t(x - 2 * y - 3)),
            }
        }
        7 => {
            let i = x + (y >> 1);
            if y % 2 == 0 {
                two(p.t(i), p.t(i + 1))
            } else {
                three(p.t(i), p.t(i + 1), p.t(i + 2))
            }
        }
        _ => {
            let z = x + 2 * y;
            let i = y + (x >> 1);
            let last = 2 * n - 3;
            if z > last {
                p.l(n - 1)
            } else if z == last {
                (p.l(n - 2) + 3 * p.l(n - 1) + 2) >> 2
            } else if z % 2 == 0 {
                two(p.l(i), p.l(i + 1))
            } else {
                three(p.l(i), p.l(i + 1), p.l(i + 2))
            }
        }
    }
}

/// [`dc_of`] at 8 bits.
#[cfg(test)]
fn dc(top: &[i32], left: &[i32], edges: Edges) -> i32 {
    dc_of::<u8>(top, left, edges)
}

/// The DC of `n` samples above and `n` left as far as they're there (8.3.1.2.3 and on).
fn dc_of<S: Sample>(top: &[i32], left: &[i32], edges: Edges) -> i32 {
    let n = top.len() as i32;
    let shift = n.trailing_zeros();
    let sum = |s: &[i32]| s.iter().sum::<i32>();
    match (edges.top, edges.left) {
        (true, true) => (sum(top) + sum(left) + n) >> (shift + 1),
        (false, true) => (sum(left) + n / 2) >> shift,
        (true, false) => (sum(top) + n / 2) >> shift,
        (false, false) => S::GREY,
    }
}

/// The longest line of samples a directional mode reads its block off: 3N + 2 for N = 8.
const LINE: usize = 26;

/// The samples around an NxN block as one line, and its two filters. The line runs up the
/// left side, through the corner and along the top: `e[N − 1 − y]` is p[−1, y], `e[N]` the
/// corner, `e[N + 1 + x]` p[x, −1] for x to 2N − 1, and that last sample once more. `f2[k]`
/// is the rounded mean of `e[k]` and `e[k + 1]`, `f3[k]` that of `e[k − 1]`, twice `e[k]` and
/// `e[k + 1]`: every sample the directional modes 3 to 7 predict is one of them.
fn filters<S: Sample, const T: usize, const N: usize>(p: &Around<T, N>) -> ([S; LINE], [S; LINE]) {
    let n = N as isize;
    let mut e = [0i32; LINE];
    for (k, v) in (0isize..).zip(e.iter_mut()).take(3 * N + 2) {
        *v = match k {
            k if k < n => p.l(n - 1 - k),
            k if k <= 3 * n => p.t(k - n - 1),
            _ => p.t(2 * n - 1),
        };
    }
    let (mut f2, mut f3) = ([S::default(); LINE], [S::default(); LINE]);
    for ((w, two), three) in e.windows(3).zip(f2.iter_mut()).zip(f3.iter_mut().skip(1)) {
        if let [a, b, c] = *w {
            *two = S::of((a + b + 1) >> 1);
            *three = S::of((a + 2 * b + c + 2) >> 2);
        }
    }
    (f2, f3)
}

/// The line a directional mode's block is read off, and how: the sample at (x, y) is entry
/// `x * step.0 + y * step.1 + first` of it. Each of the clauses' formulas (8.3.1.2.4 to
/// 8.3.1.2.9, 8.3.2.2.5 to 8.3.2.2.10) is a sample of [`filters`] chosen by one sum of x and
/// y: `x + y` going down and left, `x − y` down and right, `2x − y` for vertical-right,
/// `2y − x` for horizontal-down, `2x + y` for vertical-left and `x + 2y` for horizontal-up,
/// whose samples come from the left side going down and repeat its last one.
fn line<S: Sample, const T: usize, const N: usize>(
    p: &Around<T, N>,
    mode: u8,
) -> ([S; LINE], (isize, isize, isize)) {
    let n = N as isize;
    let (f2, f3) = filters::<S, T, N>(p);
    let two = |k: isize| usize::try_from(k).ok().and_then(|k| f2.get(k)).copied();
    let three = |k: isize| usize::try_from(k).ok().and_then(|k| f3.get(k)).copied();
    // Down the left side for horizontal-up: p[−1, y], its last sample again past the block.
    let left = |y: isize| p.l(y.min(n - 1));
    // Entry `k` of the mode's line; for a sum z that may be negative, k is z + N − 1.
    let entry = |k: isize| {
        let z = k - (n - 1);
        match mode {
            3 => three(n + 2 + k),
            4 => three(1 + k),
            5 if z < 0 => three(n + 1 + z),
            5 if z % 2 == 0 => two(n + z / 2),
            5 => three(n + (z + 1) / 2),
            6 if z < 0 => three(n - 1 - z),
            6 if z % 2 == 0 => two(n - 1 - z / 2),
            6 => three(n - (z + 1) / 2),
            7 if k % 2 == 0 => two(n + 1 + k / 2),
            7 => three(n + 2 + k / 2),
            _ if k % 2 == 0 => Some(S::of((left(k / 2) + left(k / 2 + 1) + 1) >> 1)),
            _ => {
                let i = k / 2;
                Some(S::of((left(i) + 2 * left(i + 1) + left(i + 2) + 2) >> 2))
            }
        }
    };
    let step = match mode {
        3 => (1, 1, 0),
        4 => (1, -1, n - 1),
        5 => (2, -1, n - 1),
        6 => (-1, 2, n - 1),
        7 => (2, 1, 0),
        _ => (1, 2, 0),
    };
    let mut out = [S::default(); LINE];
    for (k, v) in (0isize..).zip(out.iter_mut()).take(3 * N) {
        *v = entry(k).unwrap_or_default();
    }
    (out, step)
}

/// Predicts the NxN block at `at` from the samples `p` around it with 4x4 or 8x8 prediction's
/// `mode`, `dc` being their DC: the vertical, horizontal and DC modes each formed in a loop of
/// their own and written a row at a time, the directional ones read off their line ([`line`])
/// a sample at a time into each of the plane's lines.
#[inline(always)]
fn predict<S: Sample, const T: usize, const N: usize>(
    plane: &mut [S],
    at: At,
    p: &Around<T, N>,
    (mode, dc): (u8, i32),
) {
    match mode {
        0 => at.write(plane, &block::<S, N>(|x, _| p.t(x as isize))),
        1 => at.write(plane, &block::<S, N>(|_, y| p.l(y as isize))),
        2 => at.write(plane, &block::<S, N>(|_, _| dc)),
        _ => {
            let (line, (dx, dy, first)) = line::<S, T, N>(p, mode);
            let mut rest = plane.get_mut(at.offset..).unwrap_or_default();
            for y in 0..N as isize {
                let from = std::mem::take(&mut rest);
                let Some(row) = from.first_chunk_mut::<N>() else {
                    return;
                };
                // Bytes stored one by one, as they are read: a row put together on the stack
                // and copied out whole would wait for its bytes' stores to finish.
                for (x, sample) in (0isize..).zip(row.iter_mut()) {
                    let k = usize::try_from(x * dx + y * dy + first).unwrap_or(0);
                    *sample = line.get(k).copied().unwrap_or_default();
                }
                rest = from.get_mut(at.stride..).unwrap_or_default();
            }
        }
    }
}

/// Predicts the 4x4 luma block at `at` with `Intra4x4PredMode` `mode` (8.3.1.2).
#[inline(always)]
pub(crate) fn predict_4x4<S: Sample>(plane: &mut [S], at: At, mode: u8, edges: Edges) {
    let p = Around::<8, 4>::read(plane, at, edges);
    let dc = dc_of::<S>(p.top.get(..4).unwrap_or_default(), &p.left, edges);
    predict(plane, at, &p, (mode, dc));
}

/// Predicts the 8x8 luma block at `at` with `Intra8x8PredMode` `mode` (8.3.2.2), after
/// filtering the samples it predicts from (8.3.2.2.1).
#[inline(always)]
pub(crate) fn predict_8x8<S: Sample>(plane: &mut [S], at: At, mode: u8, edges: Edges) {
    let raw = Around::<16, 8>::read(plane, at, edges);
    let p = filtered(&raw, edges);
    let dc = dc_of::<S>(p.top.get(..8).unwrap_or_default(), &p.left, edges);
    predict(plane, at, &p, (mode, dc));
}

/// The reference sample filtering of 8x8 prediction (8.3.2.2.1).
fn filtered(p: &Around<16, 8>, edges: Edges) -> Around<16, 8> {
    let mut out = Around {
        top: p.top,
        left: p.left,
        corner: p.corner,
    };
    let three = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
    if edges.top {
        for (x, t) in out.top.iter_mut().enumerate() {
            let x = x as isize;
            *t = match x {
                0 if edges.top_left => three(p.corner, p.t(0), p.t(1)),
                0 => (3 * p.t(0) + p.t(1) + 2) >> 2,
                15 => (p.t(14) + 3 * p.t(15) + 2) >> 2,
                _ => three(p.t(x - 1), p.t(x), p.t(x + 1)),
            };
        }
    }
    if edges.top_left {
        out.corner = match (edges.top, edges.left) {
            (true, true) => three(p.t(0), p.corner, p.l(0)),
            (true, false) => (3 * p.corner + p.t(0) + 2) >> 2,
            (false, true) => (3 * p.corner + p.l(0) + 2) >> 2,
            (false, false) => p.corner,
        };
    }
    if edges.left {
        for (y, l) in out.left.iter_mut().enumerate() {
            let y = y as isize;
            *l = match y {
                0 if edges.top_left => three(p.corner, p.l(0), p.l(1)),
                0 => (3 * p.l(0) + p.l(1) + 2) >> 2,
                7 => (p.l(6) + 3 * p.l(7) + 2) >> 2,
                _ => three(p.l(y - 1), p.l(y), p.l(y + 1)),
            };
        }
    }
    out
}

/// Predicts a whole 16x16 luma macroblock (8.3.3) or a 4:2:0 chroma component's 8x8 block
/// (8.3.4), with `Intra16x16PredMode` `mode` for luma or `intra_chroma_pred_mode` for chroma.
#[inline(always)]
pub(crate) fn predict_square<const N: usize>(
    plane: &mut [impl Sample],
    at: At,
    mode: u8,
    edges: Edges,
) {
    square::<_, N>(plane, at, mode, edges);
}

/// [`predict_square`], its samples named.
#[inline(always)]
fn square<S: Sample, const N: usize>(plane: &mut [S], at: At, mode: u8, edges: Edges) {
    let edges = Edges {
        top_right: false,
        ..edges
    };
    let p = Around::<N, N>::read(plane, at, edges);
    // Luma's modes are vertical, horizontal, DC, plane; chroma's DC, horizontal, vertical,
    // plane.
    let mode = match (N, mode) {
        (8, 0) => 2,
        (8, 2) => 0,
        _ => mode,
    };
    match mode {
        0 => fill::<S, N>(plane, at, |x, _| p.top.get(x).copied().unwrap_or(S::GREY)),
        1 => fill::<S, N>(plane, at, |_, y| p.left.get(y).copied().unwrap_or(S::GREY)),
        2 if N == 16 => {
            let v = dc_of::<S>(&p.top, &p.left, edges);
            fill::<S, N>(plane, at, |_, _| v);
        }
        2 => chroma_dc(plane, at, (&p.top, &p.left), edges, [edges.left; 2]),
        _ => plane_mode(plane, at, &p),
    }
}

/// Chroma DC prediction of a 4:2:0 component's 8x8 block whose left samples are there for its
/// top four lines and its bottom four as `left` says (8.3.4): in an MBAFF frame they may lie in
/// two macroblocks, only one of them usable under constrained intra prediction.
pub(crate) fn predict_chroma_dc<S: Sample>(plane: &mut [S], at: At, edges: Edges, left: [bool; 2]) {
    let edges = Edges {
        left: left[0] || left[1],
        top_right: false,
        ..edges
    };
    let p = Around::<8, 8>::read(plane, at, edges);
    chroma_dc(plane, at, (&p.top, &p.left), edges, left);
}

/// Writes `f(x, y)` to every sample of an NxN block.
#[inline(always)]
fn fill<S: Sample, const N: usize>(plane: &mut [S], at: At, f: impl Fn(usize, usize) -> i32) {
    at.write(plane, &block::<S, N>(f));
}

/// Chroma DC prediction (8.3.4.1 to 8.3.4.3): each 4x4 block from the samples above or left
/// of it, which it prefers depending on where it lies; the left samples of the top and bottom
/// four lines are there as `rows` says.
fn chroma_dc<S: Sample>(
    plane: &mut [S],
    at: At,
    (top, left): (&[i32], &[i32]),
    edges: Edges,
    rows: [bool; 2],
) {
    for (bx, by) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let edges = Edges {
            left: rows.get(by).copied().unwrap_or(false),
            ..edges
        };
        let t = top.get(4 * bx..4 * bx + 4).unwrap_or_default();
        let l = left.get(4 * by..4 * by + 4).unwrap_or_default();
        let sum = |s: &[i32]| s.iter().sum::<i32>();
        let v = match (bx, by) {
            (1, 0) if edges.top => (sum(t) + 2) >> 2,
            (1, 0) if edges.left => (sum(l) + 2) >> 2,
            (0, 1) if edges.left => (sum(l) + 2) >> 2,
            (0, 1) if edges.top => (sum(t) + 2) >> 2,
            (1, 0) | (0, 1) => S::GREY,
            _ => dc_of::<S>(t, l, edges),
        };
        let block = At {
            offset: at.offset + 4 * bx + 4 * by * at.stride,
            ..at
        };
        fill::<S, 4>(plane, block, |_, _| v);
    }
}

/// Plane prediction of a 16x16 luma block (8.3.3.4) or 8x8 4:2:0 chroma block (8.3.4.4).
fn plane_mode<S: Sample, const N: usize>(plane: &mut [S], at: At, p: &Around<N, N>) {
    let half = N as isize / 2;
    let (mut h, mut v) = (0, 0);
    for i in 0..half {
        let w = (i + 1) as i32;
        h += w * (p.t(half + i) - p.t(half - 2 - i));
        v += w * (p.l(half + i) - p.l(half - 2 - i));
    }
    let a = 16 * (p.l(N as isize - 1) + p.t(N as isize - 1));
    let (b, c) = if N == 16 {
        ((5 * h + 32) >> 6, (5 * v + 32) >> 6)
    } else {
        ((34 * h + 32) >> 6, (34 * v + 32) >> 6)
    };
    let centre = half as i32 - 1;
    fill::<S, N>(plane, at, |x, y| {
        (a + b * (x as i32 - centre) + c * (y as i32 - centre) + 16) >> 5
    });
}

#[cfg(test)]
mod tests;
