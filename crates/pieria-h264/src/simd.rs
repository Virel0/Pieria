//! Vector instructions for the loops where a benchmark showed a gain (`docs/decisions/simd.md`),
//! each beside its scalar twin: the twin is what every other processor runs, and what the tests
//! and the `h264_simd` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, loads and stores of whole arrays the
//! types give the length of, and the rows of a plane an edge is filtered in or a block is
//! written to, read and written through [`window::Window`] once it has checked that they lie
//! in the plane. The functions take arrays and slices, never pointers.
//!
//! - **Transposing a vertical edge's lines** for the deblocking filter: a luma edge's 16 lines
//!   are 16 rows of 8 samples across it (p3 to q3), which the filter takes as 8 lanes of 16
//!   lines ([`crate::deblock`]); NEON and SSE2 interleave the rows in registers rather than
//!   move 128 samples one by one.
//! - **The 4x4 inverse transform and its addition to the prediction** (8.5.12.2, 8.5.14): four
//!   32-bit lanes, the block transposed between the row and the column pass, the sums exactly
//!   the twin's ([`crate::transform::add_4x4`]'s arithmetic), then clipped to 8 bits by
//!   saturating narrowing, which gives the same as clipping since every sum fits 16 bits.
//! - **The 8x8 inverse transform and its addition** (8.5.13.2, 8.5.14): the same in 32-bit
//!   lanes, a row's eight values in two vectors, the block transposed in 4x4 quarters before
//!   the row pass and again before the column pass, so each pass works on eight vectors whose
//!   lanes are four rows or four columns; every sum is the twin's, and the narrowing saturates
//!   as clipping does.
//! - **Inter prediction's interpolation** (8.4.2.2): the luma 6-tap filter's sums in 16-bit
//!   lanes, 8 samples to a vector, rounded and clipped by a saturating narrowing shift, which is
//!   the twin's `(sum + 16) >> 5` clipped; the centre samples' second pass in 32-bit lanes from
//!   the first pass's 16-bit sums, as the twin works them in `i32`; the means of two
//!   predictions as rounding halving adds; the chroma filter's weighted sums in 16-bit lanes,
//!   which they fit (64 times 255 at most, plus 32).
//! - **The deblocking filter's arithmetic on an edge** (8.7.2.3, 8.7.2.4): a luma edge's 16
//!   lines, or a chroma edge's 8 lines of both components together, as 16 lanes of bytes. The
//!   tests on each line (`filterSamplesFlag`, `ap`, `aq`) are byte comparisons of absolute
//!   differences. The filter at bS below 4 stays in bytes: Δ is taken as how far it is above 0
//!   and how far below, each a saturating difference cut at tC, and p1 and q1 as a mean kept
//!   within tC0 of the sample, which give the twin's numbers for tC up to 96 (table 8-17 stops
//!   at 25); chroma's filter at bS 4 is two means. The strong luma filter's sums are worked in
//!   16-bit halves, as the twin works them in `i16`, and its averages round exactly as the
//!   twin's (`(x + 4) >> 3` is a rounding shift by 3).
//! - **Edges filtered where they lie:** a vertical edge's lines are rows of the plane, turned
//!   into lanes in registers and back ([`luma_across`], [`chroma_across`]); a horizontal edge's
//!   lanes are rows of the plane already ([`luma_along`], [`chroma_along`]). Both read and
//!   write the plane through [`window::Window`].
//! - **A predicted block written where it lies** ([`put`], [`put_mean`], [`copy`], [`lift`]):
//!   its rows go to the plane through a window, and at a whole-sample vector come from the
//!   reference's rows through one made to read. These have no instructions of their own:
//!   a row is an array the compiler loads and stores whole.
//! - **Weighted prediction** (8.4.2.3.2, [`put_mixed`]): a sample of each prediction side by
//!   side as a pair of 16-bit numbers, multiplied by the pair of weights and added into a
//!   32-bit lane, which holds any two products of a sample and a 16-bit weight; then the
//!   rounding, the shift and the offset as the formulas have them, and two saturating
//!   narrowings, which clip as `Clip1` does.
//!
//! - **Finished rows copied to the picture other threads read** ([`stream`]): on x86-64 with
//!   stores that go past the caches.
//!
//! These are for samples of 8 bits. [`deep`] has the ones for samples of 9 and 10.

use crate::deblock::filter::{self, Thresholds};
use crate::mc::interp::{self, Src};
use crate::sample::Sample;

#[cfg(target_arch = "aarch64")]
mod aarch64;
mod along;
mod block;
mod deep;
mod stream;
mod weighted;
mod window;
#[cfg(target_arch = "x86_64")]
mod x86;

pub(crate) use along::{chroma_along, chroma_along_twin, luma_along, luma_along_twin};
pub(crate) use block::{copy, copy_twin, lift, lift_twin, put, put_mean, put_mean_twin, put_twin};
pub(crate) use block::{copy_of, lift_of, mean, mean_of, put_mean_of, put_of};
pub(crate) use stream::{stream, stream_twin};
pub(crate) use weighted::{Mix, put_mixed, put_mixed_twin, put_mixed_twin_of};

/// What the deblocking filter filters an edge's 16 lanes with: α and β (table 8-16) for lanes 0
/// to 7 and for lanes 8 to 15 (a luma edge's two halves alike; a chroma edge's Cb and Cr lines,
/// whose QPs may differ), each lane's tC0 (table 8-17), -1 where bS is 0 and the lane isn't
/// filtered, and whether bS is 4 on every lane (an edge's bS is 4 on all its lines or on none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// α of each half.
    pub alpha: [u8; 2],
    /// β of each half.
    pub beta: [u8; 2],
    /// tC0 of each lane, or -1 for bS 0; not read where `strong`.
    pub tc0: [i8; 16],
    /// bS 4: the strong filter (8.7.2.4) on every lane.
    pub strong: bool,
}

/// Filters a luma edge's 16 lines, each a lane of `rows` (p3, p2, p1, p0, q0, q1, q2, q3), with
/// `e`. Says whether any line was filtered; p3 and q3 are only read.
#[inline(always)]
pub(crate) fn luma_edge(rows: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_edge(rows, e);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::luma_edge(rows, e);
    }
    luma_edge_twin(rows, e)
}

/// Filters a chroma edge's 16 lines, Cb's 8 then Cr's 8, each a lane of `rows` (p1, p0, q0,
/// q1), with `e`. Says whether any line was filtered.
#[inline(always)]
pub(crate) fn chroma_edge(rows: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::chroma_edge(rows, e);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::chroma_edge(rows, e);
    }
    chroma_edge_twin(rows, e)
}

/// Filters a vertical luma edge in place: its 16 lines are rows of `plane`, `stride` apart,
/// p3 to q3 of the first from `first`, filtered with `e`. Says whether any line was filtered;
/// nothing is filtered where a line would pass the plane's end, or the lines would overlap.
#[inline(always)]
pub(crate) fn luma_across(plane: &mut [u8], first: usize, stride: usize, e: &Edge) -> bool {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return window::Window::new(plane, first, stride)
            .is_some_and(|mut w| aarch64::luma_across(&mut w, e));
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return window::Window::new(plane, first, stride)
            .is_some_and(|mut w| x86::luma_across(&mut w, e));
    }
    luma_across_twin(plane, first, stride, e)
}

/// Filters a vertical chroma edge of both components in place: its 8 lines are rows of `cb`
/// and of `cr`, `stride` apart, p1 to q1 of the first from `first`, filtered with `e`, Cb's
/// lines with its lanes 0 to 7 and Cr's with lanes 8 to 15. Says whether any line was
/// filtered; nothing is filtered where a line would pass the end of either plane, or the lines
/// would overlap.
#[inline(always)]
pub(crate) fn chroma_across(
    cb: &mut [u8],
    cr: &mut [u8],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    {
        #[cfg(target_arch = "aarch64")]
        let (vector, kernel) = (aarch64::has_neon(), aarch64::chroma_across);
        #[cfg(target_arch = "x86_64")]
        let (vector, kernel) = (x86::has_sse2(), x86::chroma_across);
        if vector {
            let windows = (
                window::Window::new(cb, first, stride),
                window::Window::new(cr, first, stride),
            );
            let (Some(mut cb), Some(mut cr)) = windows else {
                return false;
            };
            return kernel(&mut cb, &mut cr, e);
        }
    }
    chroma_across_twin(cb, cr, first, stride, e)
}

/// The `W` samples of row `i` of the rows `stride` apart from `first` in `plane`; none where
/// the rows would overlap.
fn line<S, const W: usize>(plane: &[S], first: usize, stride: usize, i: usize) -> Option<&[S; W]> {
    if stride < W {
        return None;
    }
    let at = i.checked_mul(stride)?.checked_add(first)?;
    plane.get(at..)?.first_chunk()
}

/// [`line`], to write.
fn line_mut<S, const W: usize>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    i: usize,
) -> Option<&mut [S; W]> {
    let at = i.checked_mul(stride)?.checked_add(first)?;
    plane.get_mut(at..)?.first_chunk_mut()
}

/// [`luma_across`] in plain Rust: the rows copied out, turned into lanes, filtered by
/// [`luma_edge_twin`], turned back and written over the rows in order. Its twin.
pub(crate) fn luma_across_twin<S: Sample>(
    plane: &mut [S],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let mut rows = [[S::default(); 8]; 16];
    for (i, row) in rows.iter_mut().enumerate() {
        let Some(run) = line(plane, first, stride, i) else {
            return false;
        };
        *row = *run;
    }
    let mut lanes = rows_to_lanes_twin(&rows);
    if !luma_edge_twin(&mut lanes, e) {
        return false;
    }
    for (i, row) in lanes_to_rows_twin(&lanes).iter().enumerate() {
        if let Some(run) = line_mut(plane, first, stride, i) {
            *run = *row;
        }
    }
    true
}

/// [`chroma_across`] in plain Rust: each component's rows copied out, the samples gathered into
/// lanes, filtered by [`chroma_edge_twin`], and p0 and q0 written over each row in order. Its
/// twin.
pub(crate) fn chroma_across_twin<S: Sample>(
    cb: &mut [S],
    cr: &mut [S],
    first: usize,
    stride: usize,
    e: &Edge,
) -> bool {
    let mut lanes = [[S::default(); 16]; 4];
    for (c, plane) in [&*cb, &*cr].into_iter().enumerate() {
        for i in 0..filter::CHROMA_LINES {
            let Some(run) = line::<S, 4>(plane, first, stride, i) else {
                return false;
            };
            for (lane, &s) in lanes.iter_mut().zip(run) {
                if let Some(d) = lane.get_mut(8 * c + i) {
                    *d = s;
                }
            }
        }
    }
    if !chroma_edge_twin(&mut lanes, e) {
        return false;
    }
    let [_, p0, q0, _] = &lanes;
    for (c, plane) in [cb, cr].into_iter().enumerate() {
        for i in 0..filter::CHROMA_LINES {
            let new = (p0.get(8 * c + i), q0.get(8 * c + i));
            if let (Some([_, a, b, _]), (Some(&n), Some(&m))) =
                (line_mut::<S, 4>(plane, first, stride, i), new)
            {
                (*a, *b) = (n, m);
            }
        }
    }
    true
}

/// The thresholds of half `h` of `e` as the scalar filter takes them, for 8 lines.
fn half_thresholds(e: &Edge, h: usize) -> Thresholds<8> {
    let tc0 = e.tc0.get(8 * h..8 * h + 8).unwrap_or_default();
    let lane = |i: usize| i16::from(tc0.get(i).copied().unwrap_or(-1));
    Thresholds {
        alpha: i16::from(e.alpha.get(h).copied().unwrap_or(0)),
        beta: i16::from(e.beta.get(h).copied().unwrap_or(0)),
        bs: std::array::from_fn(|i| match (e.strong, lane(i)) {
            (true, _) => 4,
            (false, c) if c < 0 => 0,
            _ => 1,
        }),
        tc0: std::array::from_fn(|i| lane(i).max(0)),
    }
}

/// Runs `filter` on each half of `rows`, its lanes widened to `i16` and narrowed back.
fn by_halves<S: Sample, const K: usize>(
    rows: &mut [[S; 16]; K],
    e: &Edge,
    filter: impl Fn(&mut [[i16; 8]; K], &Thresholds<8>) -> bool,
) -> bool {
    let mut any = false;
    for h in 0..2 {
        let mut v: [[i16; 8]; K] = std::array::from_fn(|k| {
            let row = rows.get(k).copied().unwrap_or([S::default(); 16]);
            std::array::from_fn(|i| row.get(8 * h + i).map_or(0, |s| s.int() as i16))
        });
        if !filter(&mut v, &half_thresholds(e, h)) {
            continue;
        }
        any = true;
        for (row, lane) in rows.iter_mut().zip(&v) {
            for (s, &d) in row.iter_mut().skip(8 * h).zip(lane) {
                *s = S::of(i32::from(d));
            }
        }
    }
    any
}

/// [`luma_edge`] in plain Rust, each half's 8 lines through the scalar filter: its twin.
pub(crate) fn luma_edge_twin<S: Sample>(rows: &mut [[S; 16]; 8], e: &Edge) -> bool {
    by_halves(rows, e, filter::luma_of::<S, 8>)
}

/// [`chroma_edge`] in plain Rust, Cb's lines then Cr's through the scalar filter: its twin.
pub(crate) fn chroma_edge_twin<S: Sample>(rows: &mut [[S; 16]; 4], e: &Edge) -> bool {
    by_halves(rows, e, filter::chroma_of::<S, 8>)
}

/// 16 rows of 8 samples as 8 lanes of 16: lane `k` holds sample `k` of every row.
#[inline(always)]
pub(crate) fn rows_to_lanes(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::rows_to_lanes(rows);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::rows_to_lanes(rows);
    }
    rows_to_lanes_twin(rows)
}

/// 8 lanes of 16 samples back as 16 rows of 8: the inverse of [`rows_to_lanes`].
#[inline(always)]
pub(crate) fn lanes_to_rows(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::lanes_to_rows(lanes);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::lanes_to_rows(lanes);
    }
    lanes_to_rows_twin(lanes)
}

/// The 4x4 inverse transform of the scaled coefficients `d` (raster order), rounded, added to
/// the predicted samples `px` (rows) and clipped to 8 bits.
pub(crate) fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::idct4_add(d, px);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::idct4_add(d, px);
    }
    idct4_add_twin(d, px)
}

/// The 8x8 inverse transform of the scaled coefficients `d` (raster order), rounded, added to
/// the predicted samples `px` (rows) and clipped to 8 bits.
pub(crate) fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::idct8_add(d, px);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::idct8_add(d, px);
    }
    idct8_add_twin(d, px)
}

/// [`idct8_add`] in plain Rust: its twin.
pub(crate) fn idct8_add_twin<S: Sample>(d: &[i32; 64], px: &[[S; 8]; 8]) -> [[S; 8]; 8] {
    let r = crate::transform::idct8_block(d);
    let mut out = [[S::default(); 8]; 8];
    for ((o, p), r) in out.iter_mut().zip(px).zip(&r) {
        for ((o, &p), &v) in o.iter_mut().zip(p).zip(r) {
            *o = S::clip(p.int() + v);
        }
    }
    out
}

/// [`idct4_add`] in plain Rust: its twin.
pub(crate) fn idct4_add_twin<S: Sample>(d: &[i32; 16], px: &[[S; 4]; 4]) -> [[S; 4]; 4] {
    let r = crate::transform::idct4_block(d);
    let mut out = [[S::default(); 4]; 4];
    for ((o, p), r) in out.iter_mut().zip(px).zip(&r) {
        for ((o, &p), &v) in o.iter_mut().zip(p).zip(r) {
            *o = S::clip(p.int() + v);
        }
    }
    out
}

/// [`rows_to_lanes`] a sample at a time: its twin.
pub(crate) fn rows_to_lanes_twin<S: Sample>(rows: &[[S; 8]; 16]) -> [[S; 16]; 8] {
    let mut lanes = [[S::default(); 16]; 8];
    for (i, row) in rows.iter().enumerate() {
        for (lane, &s) in lanes.iter_mut().zip(row) {
            if let Some(d) = lane.get_mut(i) {
                *d = s;
            }
        }
    }
    lanes
}

/// [`lanes_to_rows`] a sample at a time: its twin.
pub(crate) fn lanes_to_rows_twin<S: Sample>(lanes: &[[S; 16]; 8]) -> [[S; 8]; 16] {
    let mut rows = [[S::default(); 8]; 16];
    for (k, lane) in lanes.iter().enumerate() {
        for (row, &s) in rows.iter_mut().zip(lane) {
            if let Some(d) = row.get_mut(k) {
                *d = s;
            }
        }
    }
    rows
}

/// The luma half samples `b` (8-241, 8-243) of a block `w` (16, 8 or 4) by `h` (at most 16)
/// from rows `r0..r0 + h` of `src` (`r0` 2 or 3), into `out` with rows 16 apart. `src` holds
/// the block's samples with 2 columns and rows before and 3 after.
pub(crate) fn luma_horizontal(src: Src<'_>, r0: usize, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_horizontal(src, r0, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::luma_horizontal(src, r0, wh, out);
    }
    interp::horizontal_twin(src, r0, wh, out);
}

/// The luma half samples `h` (8-242, 8-244) of a block `w` by `h` from columns from `c0` (2 or
/// 3) of `src`, into `out`.
pub(crate) fn luma_vertical(src: Src<'_>, c0: usize, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_vertical(src, c0, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::luma_vertical(src, c0, wh, out);
    }
    interp::vertical_twin(src, c0, wh, out);
}

/// The luma centre half samples `j` (8-245) of a block `w` by `h`, into `out`.
pub(crate) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::luma_centre(src, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::luma_centre(src, wh, out);
    }
    interp::centre_twin(src, wh, out);
}

/// Replaces each of the `w` by `h` samples of `out` by its mean with `other`'s, rounded up.
pub(crate) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::average(out, other, wh);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::average(out, other, wh);
    }
    interp::average_twin(out, other, wh);
}

/// The luma samples at quarters (`fx`, `fy`) of a sample, one of them odd, of a block `w` by `h`
/// (table 8-12), into `out`: the means of the two whole or half samples nearest.
#[inline(always)]
pub(crate) fn luma_quarter(
    src: Src<'_>,
    fractions: (i32, i32),
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::luma_quarter(src, fractions, wh, out);
    }
    interp::quarter(src, fractions, wh, out);
}

/// The chroma prediction (8-266) of a block `w` (8, 4 or 2) by `h` (at most 8) from `src`, which
/// holds a column and row past it, with the bilinear filter's `weights` (each at most 64,
/// summing to 64), into `out` with rows 8 apart.
pub(crate) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::chroma_bilinear(src, weights, wh, out);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::chroma_bilinear(src, weights, wh, out);
    }
    interp::chroma_twin(src, weights, wh, out);
}

/// The chroma predictions (8-266) of a block `w` (8, 4 or 2) by `h` (at most 8) of both
/// components, Cb then Cr, each as [`chroma_bilinear`] makes one, at `eighths` of a sample
/// across and down (each at most 7).
#[inline(always)]
pub(crate) fn chroma_pair(
    srcs: [Src<'_>; 2],
    eighths: (u16, u16),
    wh: (usize, usize),
    out: [&mut [u8; 64]; 2],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::chroma_pair(srcs, eighths, wh, out);
    }
    for (src, out) in srcs.into_iter().zip(out) {
        chroma_bilinear(src, interp::weights(eighths), wh, out);
    }
}

#[cfg(test)]
mod tests;
