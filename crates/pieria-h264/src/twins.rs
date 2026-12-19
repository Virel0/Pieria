//! The vector code beside its scalar twin, for the `h264_simd` fuzz target to compare (see
//! `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::simd;

/// 16 rows of 8 samples.
pub type Rows = [[u8; 8]; 16];

/// 8 lanes of 16 samples.
pub type Lanes = [[u8; 16]; 8];

/// 16 rows of 8 samples turned into 8 lanes of 16, by the vector units where the processor
/// has them and by the twin, and the vector units' lanes turned back by each.
pub fn transposes(rows: &Rows) -> (Lanes, Lanes, [Rows; 2]) {
    let lanes = simd::rows_to_lanes(rows);
    let back = [
        simd::lanes_to_rows(&lanes),
        simd::lanes_to_rows_twin(&lanes),
    ];
    (lanes, simd::rows_to_lanes_twin(rows), back)
}

/// The 4x4 inverse transform of `d` added to `px`, by the vector units where the processor has
/// them and by the twin. `d` holds scaled coefficients, which fit 16 bits.
pub fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> ([[u8; 4]; 4], [[u8; 4]; 4]) {
    (simd::idct4_add(d, px), simd::idct4_add_twin(d, px))
}

pub use crate::simd::Edge;

/// The rows across a luma edge, p3 to q3, its 16 lines as lanes.
pub type LumaEdge = [[u8; 16]; 8];

/// The rows across a chroma edge, p1 to q1, Cb's 8 lines then Cr's as lanes.
pub type ChromaEdge = [[u8; 16]; 4];

/// A luma edge's 16 lines filtered with `e` by the vector units where the processor has them
/// and by the twin: the rows each gives, and whether each filtered any line. `e`'s tC0 must be
/// from -1 to 25, as table 8-17 gives them.
pub fn luma_edge(rows: &LumaEdge, e: &Edge) -> [(LumaEdge, bool); 2] {
    let (mut a, mut b) = (*rows, *rows);
    let any = (simd::luma_edge(&mut a, e), simd::luma_edge_twin(&mut b, e));
    [(a, any.0), (b, any.1)]
}

/// A chroma edge's 16 lines filtered with `e`, as [`luma_edge`].
pub fn chroma_edge(rows: &ChromaEdge, e: &Edge) -> [(ChromaEdge, bool); 2] {
    let (mut a, mut b) = (*rows, *rows);
    let any = (
        simd::chroma_edge(&mut a, e),
        simd::chroma_edge_twin(&mut b, e),
    );
    [(a, any.0), (b, any.1)]
}

/// A vertical luma edge of `plane` filtered in place with `e`, its 16 lines rows of 8 samples
/// `stride` apart from `first`, by the vector units where the processor has them and by the
/// twin: the plane each leaves, and whether each filtered any line. Any `first` and `stride`
/// may be asked; `e`'s tC0 must be from -1 to 25.
pub fn luma_across(plane: &[u8], first: usize, stride: usize, e: &Edge) -> [(Vec<u8>, bool); 2] {
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let any = (
        simd::luma_across(&mut a, first, stride, e),
        simd::luma_across_twin(&mut b, first, stride, e),
    );
    [(a, any.0), (b, any.1)]
}

/// A vertical chroma edge of the planes `cb` and `cr` filtered in place with `e`, its 8 lines
/// rows of 4 samples of each, as [`luma_across`]: Cb and Cr as each leaves them, and whether
/// each filtered any line.
pub fn chroma_across(
    [cb, cr]: [&[u8]; 2],
    first: usize,
    stride: usize,
    e: &Edge,
) -> [([Vec<u8>; 2], bool); 2] {
    let mut a = [cb.to_vec(), cr.to_vec()];
    let mut b = a.clone();
    let ([a0, a1], [b0, b1]) = (&mut a, &mut b);
    let any = (
        simd::chroma_across(a0, a1, first, stride, e),
        simd::chroma_across_twin(b0, b1, first, stride, e),
    );
    [(a, any.0), (b, any.1)]
}

/// A horizontal luma edge of `plane` filtered in place with `e`, the 8 rows of 16 samples
/// across it `stride` apart from `first`, by the vector units where the processor has them
/// and by the twin: the plane each leaves, and whether each filtered any line. Any `first`
/// and `stride` may be asked; `e`'s tC0 must be from -1 to 25.
pub fn luma_along(plane: &[u8], first: usize, stride: usize, e: &Edge) -> [(Vec<u8>, bool); 2] {
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let any = (
        simd::luma_along(&mut a, first, stride, e),
        simd::luma_along_twin(&mut b, first, stride, e),
    );
    [(a, any.0), (b, any.1)]
}

/// A horizontal chroma edge of the planes `cb` and `cr` filtered in place with `e`, the 4
/// rows of 8 samples across it in each, as [`luma_along`]: Cb and Cr as each leaves them, and
/// whether each filtered any line.
pub fn chroma_along(
    [cb, cr]: [&[u8]; 2],
    first: usize,
    stride: usize,
    e: &Edge,
) -> [([Vec<u8>; 2], bool); 2] {
    let mut a = [cb.to_vec(), cr.to_vec()];
    let mut b = a.clone();
    let ([a0, a1], [b0, b1]) = (&mut a, &mut b);
    let any = (
        simd::chroma_along(a0, a1, first, stride, e),
        simd::chroma_along_twin(b0, b1, first, stride, e),
    );
    [(a, any.0), (b, any.1)]
}

/// The 8x8 inverse transform of `d` added to `px`, by the vector units where the processor has
/// them and by the twin. `d` holds scaled coefficients, which fit 16 bits.
pub fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[[u8; 8]; 8]; 2] {
    [simd::idct8_add(d, px), simd::idct8_add_twin(d, px)]
}

/// A luma block's window of reference samples: 21 rows of 24, the block 2 rows and 2 columns
/// in.
pub type LumaWindow = [u8; 504];

/// A chroma block's window: 9 rows of 24.
pub type ChromaWindow = [u8; 216];

/// `rows` rows of `window`, `width` samples each, all of it, or where `tight` only as far as
/// the last sample needed, as at a plane's end.
fn source(window: &[u8], (rows, width): (usize, usize), tight: bool) -> crate::mc::interp::Src<'_> {
    let need = (rows - 1) * crate::mc::interp::STRIDE + width;
    crate::mc::interp::Src {
        data: window.get(..need).filter(|_| tight).unwrap_or(window),
        origin: 0,
        stride: crate::mc::interp::STRIDE,
    }
}

/// The luma predictions of a block `w` (16, 8 or 4) by `h` (16, 8 or 4) from `win` (cut short
/// where `tight`), by the vector units where the processor has them and by the twin, each from
/// `before`: half samples along rows from row `at` (2 or 3), down columns from column `at`, the
/// centre samples, and the means of `before` with `other`.
pub fn luma(
    (win, tight): (&LumaWindow, bool),
    (other, before): (&[u8; 256], &[u8; 256]),
    (w, h): (usize, usize),
    at: usize,
) -> [[[u8; 256]; 2]; 4] {
    use crate::mc::interp;
    let src = source(win, (h + 5, w + 5), tight);
    let wh = (w, h);
    let pair = |f: &dyn Fn(&mut [u8; 256]), g: &dyn Fn(&mut [u8; 256])| {
        let (mut a, mut b) = (*before, *before);
        f(&mut a);
        g(&mut b);
        [a, b]
    };
    [
        pair(&|o| simd::luma_horizontal(src, at, wh, o), &|o| {
            interp::horizontal_twin(src, at, wh, o)
        }),
        pair(&|o| simd::luma_vertical(src, at, wh, o), &|o| {
            interp::vertical_twin(src, at, wh, o)
        }),
        pair(&|o| simd::luma_centre(src, wh, o), &|o| {
            interp::centre_twin(src, wh, o)
        }),
        pair(&|o| simd::average(o, other, wh), &|o| {
            interp::average_twin(o, other, wh)
        }),
    ]
}

/// The chroma prediction of a block `w` (8, 4 or 2) by `h` (8, 4 or 2) from `win` (cut short
/// where `tight`) with `weights` (8-266, from the vector's eighths), by the vector units where
/// the processor has them and by the twin, each from `before`.
pub fn chroma(
    (win, tight): (&ChromaWindow, bool),
    weights: [u16; 4],
    (w, h): (usize, usize),
    before: &[u8; 64],
) -> [[u8; 64]; 2] {
    let src = source(win, (h + 1, w + 1), tight);
    let (mut a, mut b) = (*before, *before);
    simd::chroma_bilinear(src, weights, (w, h), &mut a);
    crate::mc::interp::chroma_twin(src, weights, (w, h), &mut b);
    [a, b]
}

/// Runs `$f::<W, P>` for a block `$w` wide (16, 8 or 4 of a luma prediction, whose rows are 16
/// apart; 8, 4 or 2 of a chroma one, whose rows are 8 apart).
macro_rules! sized {
    ($w:expr, $luma:expr, $($f:ident)::+, $($a:expr),*) => {
        match ($w, $luma) {
            (16, true) => $($f)::+::<16, 16>($($a),*),
            (8, true) => $($f)::+::<8, 16>($($a),*),
            (_, true) => $($f)::+::<4, 16>($($a),*),
            (8, false) => $($f)::+::<8, 8>($($a),*),
            (4, false) => $($f)::+::<4, 8>($($a),*),
            _ => $($f)::+::<2, 8>($($a),*),
        }
    };
}

/// A square block `w` wide of a luma prediction (or a chroma one) `p0` written over the rows
/// of `plane` from `at.0`, `at.1` apart, and the means of `p0` and `p1` written so, each
/// through a window of the plane and by its twin: the plane each leaves. Any place may be
/// asked.
pub fn block_puts(
    plane: &[u8],
    (first, stride): (usize, usize),
    (p0, p1): (&[u8], &[u8]),
    (w, luma): (usize, bool),
) -> [[Vec<u8>; 2]; 2] {
    let mut one = [plane.to_vec(), plane.to_vec()];
    let mut mean = one.clone();
    let ([a, b], [c, d]) = (&mut one, &mut mean);
    sized!(w, luma, simd::put, a, first, stride, p0);
    sized!(w, luma, simd::put_twin, b, first, stride, p0);
    sized!(w, luma, simd::put_mean, c, first, stride, (p0, p1));
    sized!(w, luma, simd::put_mean_twin, d, first, stride, (p0, p1));
    [one, mean]
}

/// A square block `w` wide (16, 8, 4 or 2) copied from the rows of `from` (from `origin.0`,
/// `origin.1` apart) over the rows of `plane` (from `at.0`, `at.1` apart), through windows of
/// both and by the twin: the plane each leaves, and whether each copied. Any places may be
/// asked.
pub fn block_copy(
    plane: &[u8],
    (first, stride): (usize, usize),
    from: &[u8],
    origin: (usize, usize),
    w: usize,
) -> [(Vec<u8>, bool); 2] {
    let src = crate::mc::interp::Src {
        data: from,
        origin: origin.0,
        stride: origin.1,
    };
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let did = match w {
        16 => (
            simd::copy::<16>(&mut a, first, stride, src),
            simd::copy_twin::<16>(&mut b, first, stride, src),
        ),
        8 => (
            simd::copy::<8>(&mut a, first, stride, src),
            simd::copy_twin::<8>(&mut b, first, stride, src),
        ),
        4 => (
            simd::copy::<4>(&mut a, first, stride, src),
            simd::copy_twin::<4>(&mut b, first, stride, src),
        ),
        _ => (
            simd::copy::<2>(&mut a, first, stride, src),
            simd::copy_twin::<2>(&mut b, first, stride, src),
        ),
    };
    [(a, did.0), (b, did.1)]
}

/// A square block `w` wide (16, 8, 4 or 2) of the rows of `from` averaged over the rows of
/// `plane`, as [`block_copy`] copies one: the plane each leaves, and whether each wrote it.
pub fn block_copy_mean(
    plane: &[u8],
    (first, stride): (usize, usize),
    from: &[u8],
    origin: (usize, usize),
    w: usize,
) -> [(Vec<u8>, bool); 2] {
    let src = crate::mc::interp::Src {
        data: from,
        origin: origin.0,
        stride: origin.1,
    };
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let did = match w {
        16 => (
            simd::copy_mean::<16>(&mut a, first, stride, src),
            simd::copy_mean_twin::<16>(&mut b, first, stride, src),
        ),
        8 => (
            simd::copy_mean::<8>(&mut a, first, stride, src),
            simd::copy_mean_twin::<8>(&mut b, first, stride, src),
        ),
        4 => (
            simd::copy_mean::<4>(&mut a, first, stride, src),
            simd::copy_mean_twin::<4>(&mut b, first, stride, src),
        ),
        _ => (
            simd::copy_mean::<2>(&mut a, first, stride, src),
            simd::copy_mean_twin::<2>(&mut b, first, stride, src),
        ),
    };
    [(a, did.0), (b, did.1)]
}

/// A square block `w` wide of a luma prediction (or a chroma one) copied from the rows of
/// `from` (from `origin.0`, `origin.1` apart) into the prediction `before`, through a window
/// of `from` and by the twin: the prediction each leaves, and whether each copied.
pub fn block_lift(
    before: &[u8],
    from: &[u8],
    origin: (usize, usize),
    (w, luma): (usize, bool),
) -> [(Vec<u8>, bool); 2] {
    let src = crate::mc::interp::Src {
        data: from,
        origin: origin.0,
        stride: origin.1,
    };
    let (mut a, mut b) = (before.to_vec(), before.to_vec());
    let did = (
        sized!(w, luma, simd::lift, &mut a, src),
        sized!(w, luma, simd::lift_twin, &mut b, src),
    );
    [(a, did.0), (b, did.1)]
}

/// Weighted prediction's `logWD`, weights and offsets (8.4.2.3.2), of any numbers.
pub type Weighting = (u32, [i32; 2], [i32; 2]);

/// A square block of the predictions `p0` and `p1` weighted by `weighting` and written as
/// [`block_puts`] writes one: the two together, the first alone and the second alone, each by
/// the vector units where the processor has them, by the twin, and a sample at a time by the
/// formulas. A weighting past what the vector units take (weights of 16 bits, `logWD` to 15,
/// offsets of 21 bits) gives nothing.
pub fn block_weighted(
    plane: &[u8],
    (first, stride): (usize, usize),
    (p0, p1): (&[u8], &[u8]),
    (w, luma): (usize, bool),
    (log_wd, weights, offsets): Weighting,
) -> Vec<[Vec<u8>; 3]> {
    use crate::weights::{self, Weight};
    let wt = Weight {
        log_wd,
        w: weights,
        o: offsets,
    };
    let formulas: [&dyn Fn(u8, u8) -> u8; 3] = [
        &|a, b| weights::two(a, b, &wt),
        &|a, _| weights::one(a, wt.w[0], wt.o[0], wt.log_wd),
        &|_, b| weights::one(b, wt.w[1], wt.o[1], wt.log_wd),
    ];
    let mixes = [
        simd::Mix::two(&wt),
        simd::Mix::one(&wt, 0),
        simd::Mix::one(&wt, 1),
    ];
    let mut all = Vec::new();
    for (m, formula) in mixes.iter().zip(formulas) {
        let Some(m) = m else {
            continue;
        };
        let mut planes = [plane.to_vec(), plane.to_vec(), plane.to_vec()];
        let [a, b, c] = &mut planes;
        sized!(w, luma, simd::put_mixed, a, first, stride, (p0, p1), m);
        sized!(w, luma, simd::put_mixed_twin, b, first, stride, (p0, p1), m);
        by_formula(c, (first, stride), (p0, p1), (w, luma), formula);
        all.push(planes);
    }
    all
}

/// [`block_weighted`]'s third way: the rows that fit the plane, each sample from `formula`.
fn by_formula(
    plane: &mut [u8],
    (first, stride): (usize, usize),
    (p0, p1): (&[u8], &[u8]),
    (w, luma): (usize, bool),
    formula: &dyn Fn(u8, u8) -> u8,
) {
    let pitch = if luma { 16 } else { 8 };
    let mut rest = plane.get_mut(first..).unwrap_or_default();
    for (r0, r1) in p0.chunks_exact(pitch).zip(p1.chunks_exact(pitch)).take(w) {
        let from = std::mem::take(&mut rest);
        let (Some(dst), Some(a), Some(b)) = (from.get_mut(..w), r0.get(..w), r1.get(..w)) else {
            return;
        };
        for ((o, &x), &z) in dst.iter_mut().zip(a).zip(b) {
            *o = formula(x, z);
        }
        rest = from.get_mut(stride..).unwrap_or_default();
    }
}

/// A square block `w` wide of a luma prediction (or a chroma one) `p` averaged over the rows
/// of `plane` from `at.0`, `at.1` apart, through a window of the plane and by the twin: the
/// plane each leaves. Any place may be asked.
pub fn block_blend(
    plane: &[u8],
    (first, stride): (usize, usize),
    p: &[u8],
    (w, luma): (usize, bool),
) -> [Vec<u8>; 2] {
    let mut planes = [plane.to_vec(), plane.to_vec()];
    let [a, b] = &mut planes;
    sized!(w, luma, simd::blend, a, first, stride, p);
    sized!(w, luma, simd::blend_twin, b, first, stride, p);
    planes
}

/// A square luma block `w` wide (16, 8 or 4) predicted at fraction `frac` of a sample (each
/// part 0 to 3) from the rows of `from` (the filters' reach from `origin.0`, rows `origin.1`
/// apart) straight over the rows of `plane` (from `at.0`, `at.1` apart), or averaged over
/// them where `mean`, by the vector units where the processor has them and by the twin: the
/// plane each leaves, and whether each wrote it. Any places may be asked.
pub fn luma_placed(
    plane: &[u8],
    at: (usize, usize),
    from: &[u8],
    origin: (usize, usize),
    (w, frac, mean): (usize, (u8, u8), bool),
) -> [(Vec<u8>, bool); 2] {
    use crate::mc::interp::luma_to_twin;
    let src = crate::mc::interp::Src {
        data: from,
        origin: origin.0,
        stride: origin.1,
    };
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let did = match w {
        16 => (
            simd::luma_to::<16, 24, 21>(&mut a, at, src, frac, mean),
            luma_to_twin::<16, 24, 21>(&mut b, at, src, frac, mean),
        ),
        8 => (
            simd::luma_to::<8, 16, 13>(&mut a, at, src, frac, mean),
            luma_to_twin::<8, 16, 13>(&mut b, at, src, frac, mean),
        ),
        _ => (
            simd::luma_to::<4, 16, 9>(&mut a, at, src, frac, mean),
            luma_to_twin::<4, 16, 9>(&mut b, at, src, frac, mean),
        ),
    };
    [(a, did.0), (b, did.1)]
}

/// A square chroma block `w` wide (8, 4 or 2) predicted with the bilinear filter's `weights`
/// from the rows of `from` straight over the rows of `plane`, as [`luma_placed`].
pub fn chroma_placed(
    plane: &[u8],
    at: (usize, usize),
    from: &[u8],
    origin: (usize, usize),
    (w, weights, mean): (usize, [u16; 4], bool),
) -> [(Vec<u8>, bool); 2] {
    use crate::mc::interp::chroma_to_twin;
    let src = crate::mc::interp::Src {
        data: from,
        origin: origin.0,
        stride: origin.1,
    };
    let (mut a, mut b) = (plane.to_vec(), plane.to_vec());
    let did = match w {
        8 => (
            simd::chroma_to::<8, 16, 9>(&mut a, at, src, weights, mean),
            chroma_to_twin::<8, 16, 9>(&mut b, at, src, weights, mean),
        ),
        4 => (
            simd::chroma_to::<4, 8, 5>(&mut a, at, src, weights, mean),
            chroma_to_twin::<4, 8, 5>(&mut b, at, src, weights, mean),
        ),
        _ => (
            simd::chroma_to::<2, 4, 3>(&mut a, at, src, weights, mean),
            chroma_to_twin::<2, 4, 3>(&mut b, at, src, weights, mean),
        ),
    };
    [(a, did.0), (b, did.1)]
}
