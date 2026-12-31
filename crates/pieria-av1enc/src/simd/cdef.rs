//! The CDEF filter (7.15.3) over a block whose neighbours all lie inside the frame: each
//! sample from itself and up to twelve neighbours, in 16-bit lanes. The values fit: samples
//! are 10 bits at most, a strength at most 60, and the taps' weights 24 together, so a
//! sample's sum stays within 24 · 60 either way. NEON and SSE4.1: the compiler leaves the
//! twin one sample at a time on both.

use super::Level;

pub(crate) mod bytes;

/// A neighbour a block's samples are filtered with: how far after a sample of the block the
/// neighbour lies in the window, counted from the window's first sample (so never before
/// it), its tap's weight, its strength (not zero) and how far a difference is shifted
/// before it is taken from the strength.
pub(crate) type Tap = (usize, i16, i16, u32);

/// A block to filter: `window` holds the plane's samples from the first any tap reads, a
/// row every `stride`; the block's first sample lies `own` after the window's first, and
/// the block is `n` × `n`, `n` 4 or 8.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'a> {
    /// The samples, from the first a tap can read.
    pub(crate) window: &'a [u16],
    /// How far apart rows start.
    pub(crate) stride: usize,
    /// Where the block's first sample lies in the window.
    pub(crate) own: usize,
    /// The block's side.
    pub(crate) n: usize,
}

/// Filters `block` with `taps` into the first `n` samples of the first `n` rows of `out`,
/// with the instructions of `at`, which the processor must have. Does nothing and gives
/// false if the window doesn't hold every row of the block and of each neighbour, or the
/// block is larger than 8 × 8.
#[inline]
pub(crate) fn filter_block(
    at: Level,
    block: &Block<'_>,
    taps: &[Tap],
    out: &mut [[u16; 8]; 8],
) -> bool {
    if block.n == 0 || block.n > 8 || !held(block, block.n - 1, taps) {
        return false;
    }
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon if block.n == 8 || block.n == 4 => {
            super::aarch64::cdef_block(block, taps, out);
        }
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 if block.n == 8 || block.n == 4 => {
            super::x86::cdef_block_sse41(block, taps, out);
        }
        _ => filter_block_twin(block, taps, out),
    }
    true
}

/// Row `i` of `block` moved `after` samples on: the block's own row for `block.own`, a
/// neighbour's for a tap's place.
#[inline]
pub(super) fn row<'a>(block: &Block<'a>, i: usize, after: usize) -> Option<&'a [u16]> {
    let from = i * block.stride + after;
    block.window.get(from..from + block.n)
}

/// Whether the window holds row `i` of `block` and of every neighbour in `taps`, and so
/// every row before it.
#[inline]
fn held(block: &Block<'_>, i: usize, taps: &[Tap]) -> bool {
    row(block, i, block.own).is_some() && taps.iter().all(|t| row(block, i, t.0).is_some())
}

/// What a window holds where a neighbour lies outside the frame: no sample is as large.
pub(crate) const GONE: u16 = u16::MAX;

/// [`filter_block`] for a block at the frame's edge, in a window that holds [`GONE`] where
/// a neighbour lies outside the frame: such a neighbour adds nothing to a sample's sum and
/// isn't among those the result is held between, as 7.15.3 leaves it out. The block's own
/// samples are never [`GONE`].
#[inline]
pub(crate) fn filter_block_edged(
    at: Level,
    block: &Block<'_>,
    taps: &[Tap],
    out: &mut [[u16; 8]; 8],
) -> bool {
    if block.n == 0 || block.n > 8 || !held(block, block.n - 1, taps) {
        return false;
    }
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon if block.n == 8 || block.n == 4 => {
            super::aarch64::cdef_block_edged(block, taps, out);
        }
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 if block.n == 8 || block.n == 4 => {
            super::x86::cdef_block_edged_sse41(block, taps, out);
        }
        _ => filter_block_edged_twin(block, taps, out),
    }
    true
}

/// [`filter_block`] in plain Rust: its twin.
#[inline]
pub(crate) fn filter_block_twin(block: &Block<'_>, taps: &[Tap], out: &mut [[u16; 8]; 8]) {
    filter_rows::<false>(block, taps, out);
}

/// [`filter_block_edged`] in plain Rust: its twin.
#[inline]
pub(crate) fn filter_block_edged_twin(block: &Block<'_>, taps: &[Tap], out: &mut [[u16; 8]; 8]) {
    filter_rows::<true>(block, taps, out);
}

/// The twins: a neighbour of [`GONE`] counts as the sample itself if `EDGED`.
#[inline]
fn filter_rows<const EDGED: bool>(block: &Block<'_>, taps: &[Tap], out: &mut [[u16; 8]; 8]) {
    for (i, line) in out.iter_mut().enumerate().take(block.n) {
        let mut v = [0i16; 8];
        for (v, &s) in v.iter_mut().zip(row(block, i, block.own).unwrap_or(&[])) {
            *v = s as i16;
        }
        let (mut sum, mut min, mut max) = ([0i16; 8], v, v);
        for &(after, weight, strength, adjust) in taps {
            let neighbours = row(block, i, after).unwrap_or(&[]);
            let each = sum.iter_mut().zip(&mut min).zip(&mut max).zip(&v);
            for ((((sum, min), max), &v), &s) in each.zip(neighbours) {
                let s = if EDGED && s == GONE { v } else { s as i16 };
                let diff = s - v;
                let magnitude = (strength - (diff.abs() >> adjust)).clamp(0, diff.abs());
                *sum += weight * if diff < 0 { -magnitude } else { magnitude };
                *min = (*min).min(s);
                *max = (*max).max(s);
            }
        }
        let each = v.iter().zip(&sum).zip(min.iter().zip(&max));
        for (d, ((&v, &sum), (&min, &max))) in line.iter_mut().take(block.n).zip(each) {
            let filtered = v + ((8 + sum - i16::from(sum < 0)) >> 4);
            *d = filtered.clamp(min, max) as u16;
        }
    }
}

#[cfg(test)]
mod tests;
