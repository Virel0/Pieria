//! The two passes of 7.11.3.4's eight-tap filter on samples of 16 bits, as the planes hold
//! them: along the rows straight from a plane into 16-bit results, then down their columns
//! into samples again. SSE4.1 for both; on aarch64 NEON for the second, and the compiler's
//! own NEON code for the first.
//!
//! Everything stays in 16 bits but the sums. The taps of `Subpel_Filters` the frames here
//! use have nothing at either end, are all even and 254 at most, so that half of one is a
//! signed byte, and their magnitudes add up to 256 at most ([`plain`] checks all four, and any
//! other taps go to the twins). Samples are under 1024,
//! so a first pass's sum is at most 1023 · 256 and its result, an eighth, at most 32,736;
//! and a second pass's sum of those times taps stays under 2^24.
//!
//! With samples under 256 the first pass fits 16 bits throughout: with halved taps, which
//! being even lose nothing, a sum is at most 255 · 128 = 32,640, and rounding half of it by 2
//! bits is rounding the whole of it by 3.

use super::Level;

pub(crate) mod bytes;

/// `InterRound0` (7.11.3.2) at 8 and 10 bits.
const ROUND0: u32 = 3;
/// `InterRound1` (7.11.3.2) for single prediction.
const ROUND1: u32 = 11;
/// `InterRound1` for a prediction from two frames.
const ROUND1_TWO: u32 = 7;

/// A run of rows to filter: the samples from the first one a filter reads, and how far
/// apart the rows start.
pub(crate) type Source<'a> = (&'a [u16], usize);

/// Whether the vector code takes `taps`: see the module's bounds.
fn plain(taps: &[i16; 8]) -> bool {
    let magnitudes: u32 = taps.iter().map(|t| u32::from(t.unsigned_abs())).sum();
    let halves = taps.iter().all(|t| t % 2 == 0 && *t <= 254);
    taps[0] == 0 && taps[7] == 0 && magnitudes <= 256 && halves
}

/// The first pass: `out[r][c] = Round2(Σt source[r][c + t] · taps[t], 3)` for `rows` rows of
/// `w` outputs, the samples under 1024, and under 256 if `narrow`. With the instructions of
/// `at`, which the processor must have. Larger samples give results that mean nothing, but no
/// panic. A source or an output too short for the block is left alone.
pub(crate) fn along(
    at: Level,
    source: Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    narrow: bool,
    out: &mut [i16],
) {
    let (samples, stride) = source;
    let read = rows.saturating_sub(1) * stride + w + 7;
    if w == 0 || rows == 0 || stride < w + 7 || samples.len() < read || out.len() < w * rows {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 if plain(taps) && (w == 4 || w % 8 == 0) => {
            super::x86::along_sse41(source, (w, rows), taps, narrow, out);
        }
        // The compiler's own NEON code for the plain loops.
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon if plain(taps) && narrow => along_halved(source, (w, rows), taps, out),
        _ => along_twin(source, (w, rows), taps, out),
    }
}

/// [`along`] in plain Rust: its twin.
pub(crate) fn along_twin(
    (samples, stride): Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        for (d, v) in line.iter_mut().zip(row.array_windows::<8>()) {
            let sum: i32 = v
                .iter()
                .zip(taps)
                .map(|(&s, &t)| i32::from(s) * i32::from(t))
                .sum();
            *d = ((sum + (1 << (ROUND0 - 1))) >> ROUND0) as i16;
        }
    }
}

/// [`along`] for samples under 256 and [`plain`] taps, in 16 bits throughout.
#[cfg(target_arch = "aarch64")]
fn along_halved(
    (samples, stride): Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    let [_, a, b, c, d, e, f, _] = taps.map(|t| t / 2);
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        for (o, v) in line.iter_mut().zip(row.array_windows::<8>()) {
            let [_, va, vb, vc, vd, ve, vf, _] = v.map(|s| s as i16);
            let sum = (va.wrapping_mul(a))
                .wrapping_add(vb.wrapping_mul(b))
                .wrapping_add(vc.wrapping_mul(c))
                .wrapping_add(vd.wrapping_mul(d))
                .wrapping_add(ve.wrapping_mul(e))
                .wrapping_add(vf.wrapping_mul(f));
            *o = sum.wrapping_add(1 << (ROUND0 - 2)) >> (ROUND0 - 1);
        }
    }
}

/// The second pass: `out[r][c] = Clip3(0, max, Round2(Σt input[r + t][c] · taps[t], 11))`
/// for `h` rows of `w` outputs, `input` holding `h + 7` rows of `w`. With the instructions of
/// `at`, which the processor must have. An input or an output too short for the block is left
/// alone.
pub(crate) fn down(
    at: Level,
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    if w == 0 || input.len() < w * (h + 7) || out.len() < w * h || max >= 1 << 15 {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 if plain(taps) && (w == 4 || w % 8 == 0) => {
            super::x86::down_sse41(input, (w, h), taps, max, out);
        }
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon if plain(taps) && w % 8 == 0 => {
            super::aarch64::taps_down(input, (w, h), taps, max, out);
        }
        _ => down_twin(input, (w, h), taps, max, out),
    }
}

/// [`down`] in plain Rust: its twin.
pub(crate) fn down_twin(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    let max = i32::from(max);
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        // The eight rows a sum reads, each cut to the width once.
        let row = |t: usize| input.get((r + t) * w..).and_then(|v| v.get(..w));
        let rows: [&[i16]; 8] = std::array::from_fn(|t| row(t).unwrap_or(&[]));
        let [a, b, c, d, e, f, g, i] = rows;
        let firsts = a.iter().zip(b).zip(c.iter().zip(d));
        let lasts = e.iter().zip(f).zip(g.iter().zip(i));
        for (o, (((a, b), (c, d)), ((e, f), (g, i)))) in line.iter_mut().zip(firsts.zip(lasts)) {
            let sum: i32 = [a, b, c, d, e, f, g, i]
                .iter()
                .zip(taps)
                .map(|(&&v, &t)| i32::from(v) * i32::from(t))
                .sum();
            *o = ((sum + (1 << (ROUND1 - 1))) >> ROUND1).clamp(0, max) as u16;
        }
    }
}

/// The second pass of one frame's part of a prediction from two:
/// `out[r][c] = Round2(Σt input[r + t][c] · taps[t], 7)`, as [`down`] takes its input. A
/// result fits 16 bits for what a first pass makes of samples of a picture with the filters
/// of 7.11.3.4. With the instructions of `at`, which the processor must have. An input or an
/// output too short for the block is left alone.
#[inline]
pub(crate) fn part(
    at: Level,
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    if w == 0 || input.len() < w * (h + 7) || out.len() < w * h {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 if plain(taps) && (w == 4 || w % 8 == 0) => {
            super::x86::part_sse41(input, (w, h), taps, out);
        }
        _ => part_twin(input, (w, h), taps, out),
    }
}

/// [`part`] in plain Rust: its twin, and what the compiler makes NEON code of.
#[inline(always)]
pub(crate) fn part_twin(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], out: &mut [i16]) {
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        let from = input.get(r * w..(r + 8) * w).unwrap_or(&[]);
        let mut sums = [0i32; 64];
        for (row, &t) in from.chunks(w).zip(taps) {
            for (s, &v) in sums.iter_mut().zip(row) {
                *s += i32::from(v) * i32::from(t);
            }
        }
        for (d, s) in line.iter_mut().zip(sums) {
            *d = ((s + (1 << (ROUND1_TWO - 1))) >> ROUND1_TWO) as i16;
        }
    }
}

#[cfg(test)]
mod tests;
