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

/// The 8x8 inverse transform of `d` added to `px`, by the vector units where the processor has
/// them and by the twin. `d` holds scaled coefficients, which fit 16 bits.
pub fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[[u8; 8]; 8]; 2] {
    [simd::idct8_add(d, px), simd::idct8_add_twin(d, px)]
}
