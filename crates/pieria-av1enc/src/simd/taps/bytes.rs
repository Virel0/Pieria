//! The two passes of the eight-tap filter for samples held in bytes, as the planes of a
//! picture of 8 bits hold them in `crate::lean`: along the rows from bytes into 16-bit
//! results, then down their columns into bytes again. The results are those of
//! [`super::along`] and [`super::down`] on the same samples in 16 bits.
//!
//! A first pass's sum of bytes times halved taps is at most 255 · 128 = 32,640, so it
//! stays in 16 bits throughout; the taps are even, so the halves lose nothing, and
//! rounding half of a sum by 2 bits is rounding the whole of it by 3. SSE4.1 multiplies
//! the bytes by the taps in pairs, NEON one tap at a time into sums of 16 bits. The second
//! pass has NEON and SSE4.1 code that narrows its results to bytes.

use super::{ROUND0, ROUND1, plain};
use crate::simd::{Kind, Level};

/// A run of rows of bytes to filter: the samples from the first one a filter reads, and
/// how far apart the rows start.
pub(crate) type Source<'a> = (&'a [u8], usize);

/// The first pass: `out[r][c] = Round2(Σt source[r][c + t] · taps[t], 3)` for `rows` rows
/// of `w` outputs, with the instructions of `at`, which the processor must have. A source
/// or an output too short for the block is left alone.
pub(crate) fn along(
    at: Level,
    source: Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    let (samples, stride) = source;
    let read = rows.saturating_sub(1) * stride + w + 7;
    if w == 0 || rows == 0 || stride < w + 7 || samples.len() < read || out.len() < w * rows {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 if plain(taps) && (w == 4 || w % 8 == 0) => {
            crate::simd::x86::along_bytes_sse41(source, (w, rows), taps, out);
        }
        #[cfg(target_arch = "aarch64")]
        Kind::Neon if plain(taps) => {
            crate::simd::aarch64::taps_along_bytes(source, (w, rows), taps, out);
        }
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

/// The second pass: `out[r][c] = Clip3(0, 255, Round2(Σt input[r + t][c] · taps[t], 11))`
/// for `h` rows of `w` outputs, `input` holding `h + 7` rows of `w`, with the instructions
/// of `at`, which the processor must have. An input or an output too short for the block
/// is left alone.
pub(crate) fn down(
    at: Level,
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    out: &mut [u8],
) {
    if w == 0 || input.len() < w * (h + 7) || out.len() < w * h {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 if plain(taps) && (w == 4 || w % 8 == 0) => {
            crate::simd::x86::down_bytes_sse41(input, (w, h), taps, out);
        }
        #[cfg(target_arch = "aarch64")]
        Kind::Neon if plain(taps) && w % 8 == 0 => {
            crate::simd::aarch64::taps_down_bytes(input, (w, h), taps, out);
        }
        _ => down_twin(input, (w, h), taps, out),
    }
}

/// [`down`] in plain Rust: its twin.
pub(crate) fn down_twin(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], out: &mut [u8]) {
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
            *o = ((sum + (1 << (ROUND1 - 1))) >> ROUND1).clamp(0, 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
