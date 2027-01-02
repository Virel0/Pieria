//! The vector code beside its twins, for the `h264enc_simd` fuzz target to compare and the
//! `kernels` example to time (see `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::deblock::Edge;
use crate::interp::{Half, Plane};
use crate::simd;

/// An instruction set the processor can run.
#[derive(Debug, Clone, Copy)]
pub struct Set(simd::Level);

/// Every one of them, the twins' first.
pub fn sets() -> Vec<Set> {
    simd::sets().into_iter().map(Set).collect()
}

/// The sum of absolute differences of two blocks.
pub fn sad<const W: usize, const H: usize>(at: Set, a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::sad(at.0, a, &b.each_ref())
}

/// The same of a block and the one from `start` on in `plane`, 24 samples a line.
pub fn sad_plane(at: Set, a: &[[u8; 8]; 8], plane: &[u8], start: usize) -> u32 {
    simd::sad_plane(at.0, a, plane, start, 24)
}

/// The same of a block and the one from sample `x` of `lines` on, up to `limit`.
pub fn sad_within<const W: usize, const H: usize>(
    at: Set,
    a: &[[u8; W]; H],
    lines: &[[u8; 32]; H],
    x: usize,
    limit: u32,
) -> u32 {
    let lines = lines.each_ref().map(<[u8; 32]>::as_slice);
    simd::sad_within(at.0, a, &lines, x, limit)
}

/// The sum of squared differences of two blocks.
pub fn squares<const W: usize, const H: usize>(at: Set, a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::squares(at.0, a, b)
}

/// Of each 8x8 block of a macroblock, the sum of its samples and that of their squares.
pub fn sums(at: Set, y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    simd::sums(at.0, y)
}

/// The sum of their 4x4 transforms' differences.
pub fn satd<const W: usize, const H: usize>(at: Set, a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    simd::satd(at.0, a, b)
}

/// The same of a single 4x4 block.
pub fn satd_4x4(at: Set, a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    simd::satd_4x4(at.0, a, b)
}

/// The sum of their 8x8 transforms' differences.
pub fn satd_8x8<const W: usize, const H: usize>(
    at: Set,
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    simd::satd_8x8(at.0, a, b)
}

/// The samples at half places around a block.
pub struct Planes([Plane; 3]);

impl Planes {
    /// The lines of the three planes that mean something for a block of `size`.
    pub fn used(&self, size: (usize, usize)) -> Vec<&[u8]> {
        let lines = self
            .0
            .iter()
            .flat_map(|plane| plane.iter().take(size.1 + 2));
        lines.filter_map(|line| line.get(..size.0 + 2)).collect()
    }
}

/// The samples around a block of `size`, 8 or 16 each way, from `lines`.
pub fn halves(at: Set, lines: &[[u8; 32]; 23], size: (usize, usize)) -> Planes {
    let lines = lines.each_ref();
    let lines = lines.get(..size.1 + 7).unwrap_or_default();
    Planes([Half::Across, Half::Down, Half::Centre].map(|half| {
        let mut out = Plane::default();
        simd::half(at.0, half, lines, size.0 + 2, &mut out);
        out
    }))
}

/// The 4x4 forward transform of a residual.
pub fn forward_4x4(at: Set, r: &[[i16; 4]; 4]) -> [i16; 16] {
    simd::forward_4x4(at.0, r)
}

/// The 8x8 forward transform of a residual.
pub fn forward_8x8(at: Set, r: &[[i16; 8]; 8]) -> [i16; 64] {
    simd::forward_8x8(at.0, r)
}

/// A prediction with the 8x8 inverse transform of `d` added, whose sums keep to 16 bits.
pub fn add_8x8(at: Set, d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    simd::add_8x8(at.0, d, prediction)
}

/// The levels of a block of 16 or 64: magnitudes times `by`, rounded by `rounding.0` and
/// shifted by `rounding.1`.
pub fn levels<const N: usize>(
    at: Set,
    w: &[i16; N],
    by: &[i16; N],
    rounding: (i32, u32),
) -> [i16; N] {
    simd::levels(at.0, w, by, rounding)
}

/// What the deblocking filter is told of an edge: α and β, each line's tC0 with −1 for one that
/// stays, and whether it is strong.
pub type Told = ([u8; 2], [i8; 16], bool);

fn edge(([alpha, beta], tc0, strong): Told) -> Edge {
    Edge {
        alpha,
        beta,
        tc0,
        strong,
    }
}

/// The deblocking filter on a luma edge between the first four lines of `samples` and the others,
/// and on one across lines of eight.
pub fn deblock_luma(at: Set, samples: &[[u8; 16]; 8], e: Told) -> [[[u8; 16]; 8]; 2] {
    let (mut down, mut across) = (*samples, *samples);
    simd::luma_down(at.0, &mut down, &edge(e));
    let lines = across.as_flattened_mut().as_chunks_mut().0;
    if let Some(lines) = lines.first_chunk_mut() {
        simd::luma_across(at.0, lines, &edge(e));
    }
    [down, across]
}

/// The same on chroma edges, across lines of four.
pub fn deblock_chroma(at: Set, samples: &[[u8; 16]; 4], e: Told) -> [[[u8; 16]; 4]; 2] {
    let (mut down, mut across) = (*samples, *samples);
    simd::chroma_down(at.0, &mut down, &edge(e));
    let lines = across.as_flattened_mut().as_chunks_mut().0;
    if let Some(lines) = lines.first_chunk_mut() {
        simd::chroma_across(at.0, lines, &edge(e));
    }
    [down, across]
}
