//! Vector instructions for the loops where a benchmark showed a gain (`docs/decisions/simd.md`):
//! SSE4.1 on x86-64. The plain x86-64 the crate is compiled for has no 32-bit multiplication in
//! vectors and no table lookup by a shuffle, and the compiler doesn't find the instructions that
//! multiply pairs of numbers and add the two products. Elsewhere, and in every other loop,
//! what the compiler makes of the plain Rust was as fast or faster.
//!
//! Each function here has a twin in plain Rust, which is what every other processor runs, and
//! what the tests and the `hevc_simd` fuzz target compare it with, bit for bit.
//!
//! The only `unsafe` is calling a function compiled for the instructions right after checking
//! at run time that the processor has them, and loads and stores of whole arrays the types give
//! the length of, taken from slices with a check.
//!
//! - **Interpolation** (8.5.3.3.3) from samples of 10 bits, and down the lines a filter across
//!   left: the sums in 32-bit lanes, whose low halves are kept, not saturated, since that is
//!   what the twin keeps. From samples of 8 bits: in 16-bit lanes, which hold every sum, as
//!   the positive taps come to 88 at most and the negative ones to -24, and no pair of
//!   products passes 16 bits either.
//! - **A stage of the inverse transforms** (8.6.4.2): the twin's sums, eight columns at a time,
//!   or a block of 4's four, whose lines two registers hold. At most 32 products of 16 bits and 90
//!   are added, which 32 bits hold, so their order doesn't matter; the narrowing saturates,
//!   which is the clip a stage ends with.
//! - **Adding a residual** (8.6.7): the twin's saturating sums, in 16-bit lanes.
//! - **Predictions turned into samples** (8.5.3.3.4), one or the mean of two: the twin's sums in
//!   16-bit lanes, saturating where it does, sixteen samples at a time and then eight, four and
//!   two. The compiler's own loops take blocks under sixteen across a sample at a time.
//!   With weights: the twin's sums in 32-bit lanes; narrowing them saturates, which the clip to
//!   a sample's range after it hides.
//! - **Angular intra prediction** (8.4.4.2.6): the weighted mean of two samples as the first
//!   plus a part of their difference, a product of at most 31 times 1023, which 16 bits hold.
//! - **Deblocking a luma edge** (8.7.2.5.3): its eight lines at once, in 16-bit lanes as the
//!   twin's, every filter worked out and each line's picked by masks; and a chroma edge's four.
//! - **Sample adaptive offset** (8.7.3): a register of samples at a time, the offset of each
//!   looked up by a shuffle. Bytes are offset less 128, where saturating as signed numbers is
//!   the clip to 0 and 255.
//! - **Finished samples**, copied to the picture others read and to the frame handed on: stored
//!   past the processor's caches, so that memory isn't read first only to be overwritten and
//!   the lines still in use aren't pushed out of a cache the threads share. Each function ends
//!   with the fence that orders such stores before anything the thread does after, such as
//!   publishing the lines (`docs/decisions/simd.md`).

use crate::deblock::edge::{self, Place, Rules};
use crate::inter::interp::{self, Source};
use crate::inter::put::{self, Explicit, Target};
use crate::intra;
use crate::output;
use crate::plane::{Sample, lines, lines_mut};
use crate::sao::{self, Area};
use crate::transform::stage as twin;
use crate::transform::{self, Kind};

#[cfg(target_arch = "x86_64")]
mod x86;

/// Filters the `wh` samples of 10 bits from `src` across with `taps`, an interpolation
/// filter's, into `out`, a line after another, the sums shifted down by `shift`.
pub(crate) fn across_words<const N: usize>(
    src: Source<'_, u16>,
    wh: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::across_words(src, wh, taps, shift, out) };
    }
    interp::across(src, wh, taps, shift, out);
}

/// [`across_words`], down.
pub(crate) fn down_words<const N: usize>(
    src: Source<'_, u16>,
    wh: [usize; 2],
    taps: &[i16; N],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down(src, wh, taps, shift, out) };
    }
    interp::down(src, wh, taps, shift, out);
}

/// Filters the `wh` samples of 8 bits from `src` across with `taps`, an interpolation filter's,
/// into `out`, a line after another.
pub(crate) fn across_bytes<const N: usize>(
    src: Source<'_, u8>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::across_bytes(src, wh, taps, out) };
    }
    interp::across(src, wh, taps, 0, out);
}

/// [`across_bytes`], down.
pub(crate) fn down_bytes<const N: usize>(
    src: Source<'_, u8>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down(src, wh, taps, 0, out) };
    }
    interp::down(src, wh, taps, 0, out);
}

/// Filters the lines a filter across left down, the sums shifted down by 6.
pub(crate) fn down_again<const N: usize>(
    src: Source<'_, i16>,
    wh: [usize; 2],
    taps: &[i16; N],
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::down(src, wh, taps, 6, out) };
    }
    interp::down_again(src, wh, taps, out);
}

/// Writes the prediction `p` as [`put::one`] does.
pub(crate) fn put_one<S: Sample>(to: Target<'_, S>, p: &[i16], w: usize, bit_depth: u32) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::put_plain::<S, false>(to, [p, p], w, bit_depth) };
    }
    put::one(to, p, w, bit_depth);
}

/// Writes the mean of the predictions `p` and `q` as [`put::mean`] does.
pub(crate) fn put_mean<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    q: &[i16],
    w: usize,
    bit_depth: u32,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::put_plain::<S, true>(to, [p, q], w, bit_depth) };
    }
    put::mean(to, p, q, w, bit_depth);
}

/// Writes the prediction `p` with its weight and offset as [`put::weighted`] does.
pub(crate) fn put_weighted<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    w: usize,
    bit_depth: u32,
    log2: u32,
    weight: (i32, i32),
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        let lists = [weight; 2];
        let e = Explicit { log2, lists };
        // SAFETY: as in `across_words`.
        return unsafe { x86::put_weighted::<S, false>(to, p, p, w, bit_depth, e) };
    }
    put::weighted(to, p, w, bit_depth, log2, weight);
}

/// Writes the predictions `p` and `q` with their weights and offsets as [`put::weighted_mean`]
/// does.
pub(crate) fn put_weighted_mean<S: Sample>(
    to: Target<'_, S>,
    p: &[i16],
    q: &[i16],
    w: usize,
    bit_depth: u32,
    e: Explicit,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::put_weighted::<S, true>(to, p, q, w, bit_depth, e) };
    }
    put::weighted_mean(to, p, q, w, bit_depth, e);
}

/// Transforms the first `columns` columns of the `n` by `n` block `input` as [`twin::run`]
/// does, whose numbers it gives in the first `columns` lines of `out`.
pub(crate) fn stage(
    kind: Kind,
    input: &[i16],
    n: usize,
    area: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe {
            match n {
                4 => x86::stage_4(input, kind == Kind::Dst, shift, out),
                8 => x86::stage::<8>(input, area, shift, out),
                16 => x86::stage::<16>(input, area, shift, out),
                _ => x86::stage::<32>(input, area, shift, out),
            }
        };
    }
    twin::run(kind, input, n, area, shift, out);
}

/// Adds the lines of `n` numbers in `residual`, `n` a transform block's size, to those of `to` as
/// [`transform::add_block`] does.
pub(crate) fn add_block<S: Sample>(to: Target<'_, S>, residual: &[i16], n: usize, bit_depth: u32) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe {
            match n {
                4 => x86::add_block::<S, 4>(to, residual, bit_depth),
                8 => x86::add_block::<S, 8>(to, residual, bit_depth),
                16 => x86::add_block::<S, 16>(to, residual, bit_depth),
                _ => x86::add_block::<S, 32>(to, residual, bit_depth),
            }
        };
    }
    transform::add_block(to, residual, n, bit_depth);
}

/// Filters the luma edge at `to` of `data` as [`edge::luma`] does, and says the same of it.
pub(crate) fn luma_edge<S: Sample>(data: &mut [S], to: Place, rules: &Rules) -> [Option<bool>; 2] {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        if let Some(done) = unsafe { x86::luma_edge(data, to, rules) } {
            return done;
        }
    }
    edge::luma(data, to, rules)
}

/// Filters four lines of a chroma edge as [`edge::chroma`] does.
pub(crate) fn chroma_edge<S: Sample>(
    data: &mut [S],
    to: Place,
    tc: i16,
    keep: [bool; 2],
    most: i16,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        if unsafe { x86::chroma_edge(data, to, tc, keep, most) }.is_some() {
            return;
        }
    }
    edge::chroma(data, to, tc, keep, most);
}

/// Predicts an angular mode's block from `refs` as [`intra::angular`] does.
pub(crate) fn angular<S: Sample, const N: usize>(
    refs: &[u16; 97],
    angle: i32,
    swapped: bool,
    to: Target<'_, S>,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::angular::<S, N>(refs, angle, swapped, to) };
    }
    intra::angular::<S, N>(refs, angle, swapped, to);
}

/// Offsets a line of samples, `lines` its own and its neighbours', as [`sao::edge_line`] does.
#[inline]
pub(crate) fn edge_line<S: Sample>(lines: [&[S]; 3], out: &mut [S], offsets: [i16; 4], most: i16) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        if unsafe { x86::edge_line(lines, out, offsets, most) } {
            return;
        }
    }
    sao::edge_line(lines, out, offsets, most);
}

/// Offsets the samples of `area`, whose neighbours lie `away` from them, a line at a time as
/// [`edge_line`] does.
pub(crate) fn edge_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    away: [isize; 2],
    offsets: [i16; 4],
    most: i16,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        if unsafe { x86::edge_lines(src, out, area, away, offsets, most) } {
            return;
        }
    }
    sao::edge_lines(src, out, area, away, offsets, most);
}

/// Offsets a line of samples as [`sao::band_line`] does.
pub(crate) fn band_line<S: Sample>(
    s: &[S],
    out: &mut [S],
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) {
    let area = Area {
        at: 0,
        to: 0,
        stride: s.len(),
        w: s.len(),
        lines: 1,
    };
    band_lines(s, out, area, position, offsets, bit_depth);
}

/// Offsets the samples of `area` as [`sao::band_lines`] does.
pub(crate) fn band_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        if unsafe { x86::band_lines(src, out, area, position, offsets, bit_depth) } {
            return;
        }
    }
    sao::band_lines(src, out, area, position, offsets, bit_depth);
}

/// Copies `from` to `to`, of as many samples, which nothing reads or writes again soon.
pub(crate) fn copy<S: Sample>(from: &[S], to: &mut [S]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::copy(from, to) };
    }
    for (to, &from) in to.iter_mut().zip(from) {
        *to = from;
    }
}

/// Copies the samples of `area` from `src` to `out`, which nothing reads or writes again soon.
pub(crate) fn copy_lines<S: Sample>(src: &[S], out: &mut [S], area: Area) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        return unsafe { x86::copy_lines(src, out, area) };
    }
    let from = lines(src, area.at, area.stride, area.w);
    let to = lines_mut(out, area.to, area.stride, area.w);
    for (from, to) in from.zip(to).take(area.lines) {
        to.copy_from_slice(from);
    }
}

/// Writes the numbers `from`, shifted up by `up`, as [`output::raised`] does.
pub(crate) fn raised(from: &[u16], up: u32, to: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        let done = unsafe { x86::raised(from, up, to) };
        let from = from.get(done..).unwrap_or_default();
        return output::raised(from, up, to.get_mut(done * 2..).unwrap_or_default());
    }
    output::raised(from, up, to);
}

/// Writes the samples `u` and `v` in turns, shifted up by `up`, as [`output::pairs`] does.
pub(crate) fn pairs<S: Sample>(u: &[S], v: &[S], up: u32, to: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: as in `across_words`.
        let done = unsafe { x86::pairs(u, v, up, to) };
        let [u, v] = [u, v].map(|s| s.get(done..).unwrap_or_default());
        let to = to.get_mut(done * 2 * size_of::<S>()..);
        return output::pairs(u, v, up, to.unwrap_or_default());
    }
    output::pairs(u, v, up, to);
}

#[cfg(test)]
mod tests;
