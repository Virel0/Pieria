//! Intra prediction (ITU-T H.264, 8.3): 4x4 and 8x8 luma blocks, 16x16 luma, and 4:2:0 chroma.
//! Each predictor reads the neighbouring samples from the picture being decoded, before
//! deblocking, and writes the prediction in the block's place.

use crate::sample::Sample;

mod angles;

use angles::directional_rows;

/// Which neighbouring samples a block may predict from (8.3.1.2 and on): those left of it,
/// above it, above and right of it, and the one above and left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Edges {
    pub(crate) left: bool,
    pub(crate) top: bool,
    pub(crate) top_right: bool,
    pub(crate) top_left: bool,
}

impl Edges {
    /// Those of them that 4x4 or 8x8 prediction's mode `mode` predicts from: vertical, diagonal
    /// down-left and vertical-left take nothing from the left, and horizontal and horizontal-up
    /// nothing from above.
    #[inline(always)]
    fn of_mode(self, mode: u8) -> Self {
        match mode {
            0 | 3 | 7 => Self {
                left: false,
                ..self
            },
            1 | 8 => Self { top: false, ..self },
            _ => self,
        }
    }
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

    /// Writes the NxN block's `rows`, checked once to lie in the plane; where they don't all,
    /// those that do, which none of a picture's blocks meets.
    #[inline(always)]
    pub(crate) fn write<S: Sample, const N: usize>(self, plane: &mut [S], rows: &[[S; N]; N]) {
        crate::simd::put_of::<S, N, N>(plane, self.offset, self.stride, rows.as_flattened());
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
        // Nearly every block's: the samples above as an array of a size the compiler knows,
        // those past the block its last one's where the ones above and right aren't there.
        let all = above.and_then(|row| row.first_chunk::<T>());
        let near = above.and_then(|row| row.first_chunk::<L>());
        let whole = above.and_then(|row| row.get(..if edges.top_right { T } else { L.min(T) }));
        match whole {
            _ if !edges.top => {}
            _ if (edges.top_right || L >= T) && all.is_some() => {
                if let Some(row) = all {
                    top = row.map(|v| v.int());
                }
            }
            _ if !edges.top_right && L < T && near.is_some() => {
                if let Some(row) = near {
                    top = [row.last().map_or(S::GREY, |&v| v.int()); T];
                    if let Some(first) = top.first_chunk_mut::<L>() {
                        *first = row.map(|v| v.int());
                    }
                }
            }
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
        if edges.left
            && let Some(first) = at.offset.checked_sub(1)
        {
            for (y, l) in left.iter_mut().enumerate() {
                *l = plane
                    .get(first + y * at.stride)
                    .map_or(S::GREY, |&v| v.int());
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

/// The NxN block predicted from the samples `p` around it with 4x4 or 8x8 prediction's `mode`,
/// `edges` saying which of them are there: the vertical, horizontal and DC modes each a row
/// repeated or a sample spread, the directional ones' rows copied off their lines
/// ([`directional_rows`]).
#[inline(always)]
fn predict<S: Sample, const T: usize, const N: usize>(
    p: &Around<T, N>,
    (mode, edges): (u8, Edges),
) -> [[S; N]; N] {
    match mode {
        0 => [std::array::from_fn(|x| S::clip(p.t(x as isize))); N],
        1 => p.left.map(|l| [S::clip(l); N]),
        2 => {
            let dc = dc_of::<S>(p.top.get(..N).unwrap_or_default(), &p.left, edges);
            [[S::clip(dc); N]; N]
        }
        _ => directional_rows(p, mode),
    }
}

/// The 4x4 luma block at `at` predicted with `Intra4x4PredMode` `mode` (8.3.1.2), for its
/// residual to be added to before it is written.
#[inline(always)]
pub(crate) fn predicted_4x4<S: Sample>(plane: &[S], at: At, mode: u8, edges: Edges) -> [[S; 4]; 4] {
    let p = Around::<8, 4>::read(plane, at, edges.of_mode(mode));
    predict(&p, (mode, edges))
}

/// The 8x8 luma block at `at` predicted with `Intra8x8PredMode` `mode` (8.3.2.2), after
/// filtering the samples it predicts from (8.3.2.2.1).
#[inline(always)]
pub(crate) fn predicted_8x8<S: Sample>(plane: &[S], at: At, mode: u8, edges: Edges) -> [[S; 8]; 8] {
    let edges = edges.of_mode(mode);
    let raw = Around::<16, 8>::read(plane, at, edges);
    let p = filtered(&raw, edges);
    predict(&p, (mode, edges))
}

/// Predicts the 4x4 luma block at `at` with `Intra4x4PredMode` `mode` in its place.
#[cfg(test)]
pub(crate) fn predict_4x4<S: Sample>(plane: &mut [S], at: At, mode: u8, edges: Edges) {
    at.write(plane, &predicted_4x4(plane, at, mode, edges));
}

/// Predicts the 8x8 luma block at `at` with `Intra8x8PredMode` `mode` in its place.
#[cfg(test)]
pub(crate) fn predict_8x8<S: Sample>(plane: &mut [S], at: At, mode: u8, edges: Edges) {
    at.write(plane, &predicted_8x8(plane, at, mode, edges));
}

/// The reference sample filtering of 8x8 prediction (8.3.2.2.1).
fn filtered(p: &Around<16, 8>, edges: Edges) -> Around<16, 8> {
    let mut out = Around {
        top: p.top,
        left: p.left,
        corner: p.corner,
    };
    let three = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
    // Every sample between two others with both, then the first and the last: the three
    // samples of each taken from the line at three places, a sample apart.
    let between = |to: &mut [i32], from: &[i32]| {
        let (before, at, after) = (from, from.get(1..), from.get(2..));
        let (Some(at), Some(after)) = (at, after) else {
            return;
        };
        let within = to.iter_mut().skip(1).zip(before).zip(at).zip(after);
        for (((v, &a), &b), &c) in within {
            *v = three(a, b, c);
        }
    };
    let first = |a: i32, b: i32| three(if edges.top_left { p.corner } else { a }, a, b);
    if edges.top {
        between(&mut out.top, &p.top);
        out.top[0] = first(p.top[0], p.top[1]);
        out.top[15] = (p.top[14] + 3 * p.top[15] + 2) >> 2;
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
        between(&mut out.left, &p.left);
        out.left[0] = first(p.left[0], p.left[1]);
        out.left[7] = (p.left[6] + 3 * p.left[7] + 2) >> 2;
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
        0 => at.write(plane, &[p.top.map(S::clip); N]),
        1 => at.write(plane, &p.left.map(|l| [S::clip(l); N])),
        2 if N == 16 => {
            let v = dc_of::<S>(&p.top, &p.left, edges);
            at.write(plane, &[[S::clip(v); N]; N]);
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
    let of = |by: usize| {
        let edges = Edges {
            left: rows.get(by).copied().unwrap_or(false),
            ..edges
        };
        let l = left.get(4 * by..4 * by + 4).unwrap_or_default();
        [0, 1].map(|bx: usize| {
            let t = top.get(4 * bx..4 * bx + 4).unwrap_or_default();
            // The blocks off the diagonal take one side alone where they can.
            let edges = match (bx, by) {
                (1, 0) if edges.top => Edges {
                    left: false,
                    ..edges
                },
                (0, 1) if edges.left => Edges {
                    top: false,
                    ..edges
                },
                _ => edges,
            };
            dc_of::<S>(t, l, edges)
        })
    };
    let lines = [0, 1].map(|by| {
        let [a, b] = of(by).map(S::clip);
        [a, a, a, a, b, b, b, b]
    });
    let [upper, lower] = lines;
    let rows = [upper, upper, upper, upper, lower, lower, lower, lower];
    at.write(plane, &rows);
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
