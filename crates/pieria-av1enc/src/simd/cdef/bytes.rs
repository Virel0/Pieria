//! The CDEF filter (7.15.3) over a block of 8 × 8 samples held in bytes whose neighbours
//! all lie inside the frame, as a picture of 8 bits is filtered in `crate::lean`: what
//! [`super::filter_block`] gives of the same samples in 16 bits. A sample and its
//! neighbours take a byte each, so two rows of the block fill a register of sixteen: a
//! neighbour's share is at most its strength, 15, and those of one weight add up in a
//! byte with a sign, to be widened once a row pair, times the weight. NEON and SSE4.1.

use super::Tap;
use crate::simd::{Kind, Level};

/// A block of 8 × 8 bytes to filter: `window` holds the plane's samples from the first any
/// tap reads, a row every `stride`, and the block's first sample lies `own` after the
/// window's first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'a> {
    /// The samples, from the first a tap can read.
    pub(crate) window: &'a [u8],
    /// How far apart rows start.
    pub(crate) stride: usize,
    /// Where the block's first sample lies in the window.
    pub(crate) own: usize,
}

/// The block's side.
pub(crate) const N: usize = 8;

/// Row `i` of `block` moved `after` samples on.
#[inline]
fn row<'a>(block: &Block<'a>, i: usize, after: usize) -> Option<&'a [u8; N]> {
    block.window.get(i * block.stride + after..)?.first_chunk()
}

/// Whether the window holds the last row of `block` and of every neighbour in `taps`, and
/// so every row before it.
#[inline]
fn held(block: &Block<'_>, taps: &[Tap]) -> bool {
    row(block, N - 1, block.own).is_some() && taps.iter().all(|t| row(block, N - 1, t.0).is_some())
}

/// Whether the vector code takes `taps`: weights of 1 to 4, strengths of a byte, and for
/// each weight strengths that add up to 127 at most, which a filter's always do.
pub(in crate::simd) fn narrow(taps: &[Tap]) -> bool {
    let mut sums = [0i32; 4];
    for &(_, weight, strength, _) in taps {
        let Some(sum) = usize::try_from(weight - 1)
            .ok()
            .and_then(|w| sums.get_mut(w))
        else {
            return false;
        };
        if !(1..=127).contains(&strength) {
            return false;
        }
        *sum += i32::from(strength);
    }
    sums.iter().all(|&sum| sum <= 127)
}

/// Filters `block` with `taps` into `out`, with the instructions of `at`, which the
/// processor must have. Does nothing and gives false if the window doesn't hold every row
/// of the block and of each neighbour.
#[inline]
pub(crate) fn filter_block(
    at: Level,
    block: &Block<'_>,
    taps: &[Tap],
    out: &mut [[u8; N]; N],
) -> bool {
    if !held(block, taps) {
        return false;
    }
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon if narrow(taps) => crate::simd::aarch64::cdef_bytes(block, taps, out),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 if narrow(taps) => crate::simd::x86::cdef_bytes_sse41(block, taps, out),
        _ => filter_block_twin(block, taps, out),
    }
    true
}

/// [`filter_block`] in plain Rust: its twin.
#[inline]
pub(crate) fn filter_block_twin(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) {
    for (i, line) in out.iter_mut().enumerate() {
        let Some(own) = row(block, i, block.own) else {
            return;
        };
        let v = own.map(i16::from);
        let (mut sum, mut min, mut max) = ([0i16; N], v, v);
        for &(after, weight, strength, adjust) in taps {
            let Some(neighbours) = row(block, i, after) else {
                return;
            };
            let each = sum.iter_mut().zip(&mut min).zip(&mut max).zip(&v);
            for ((((sum, min), max), &v), &s) in each.zip(neighbours) {
                let s = i16::from(s);
                let diff = s - v;
                let magnitude = (strength - (diff.abs() >> adjust.min(15))).clamp(0, diff.abs());
                *sum += weight * if diff < 0 { -magnitude } else { magnitude };
                *min = (*min).min(s);
                *max = (*max).max(s);
            }
        }
        let each = v.iter().zip(&sum).zip(min.iter().zip(&max));
        for (d, ((&v, &sum), (&min, &max))) in line.iter_mut().zip(each) {
            let filtered = v + ((8 + sum - i16::from(sum < 0)) >> 4);
            *d = filtered.clamp(min, max) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
