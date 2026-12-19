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
