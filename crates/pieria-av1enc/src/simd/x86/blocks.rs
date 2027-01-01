//! A block's sum of absolute differences for the block sizes a search measures: each row
//! is a fixed number of registers, read from its plane's row without a check for each, and
//! the sums stay in a register from one look at the bound to the next.
//!
//! Pictures of 8 bits, whose samples the planes still hold in 16 bits each, are summed
//! from bytes: sixteen samples at a time are packed into a register and `PSADBW` sums their
//! absolute differences, where the 16-bit lanes take eight samples and five instructions
//! to do the same.

use std::arch::x86_64::{
    __m128i, _mm_add_epi64, _mm_avg_epu8, _mm_avg_epu16, _mm_cvtsi128_si64, _mm_packus_epi16,
    _mm_sad_epu8, _mm_setzero_si128, _mm_unpackhi_epi64, _mm_unpacklo_epi64,
};

use super::{add_differences, load_u16, sad_block_inner, sum_u32x4};
use crate::simd::rows::{LOOK, Pair};

mod wide;

/// [`crate::simd::rows::sad_block`] with SSE4.1.
pub(in crate::simd) fn sad_block_sse41(pair: &Pair<'_>, stop: u64) -> u64 {
    // With AVX2, sixteen samples at a time where the block has them.
    let fits = pair.block.1 >= pair.n && pair.against.1 >= pair.n;
    if fits && pair.n >= 16 && super::wide() {
        match pair.n {
            16 => return checked_wide!(wide::words::<16>(pair, stop)),
            32 => return checked_wide!(wide::words::<32>(pair, stop)),
            64 => return checked_wide!(wide::words::<64>(pair, stop)),
            _ => {}
        }
    }
    checked!(sad_block_sized(pair, stop, false))
}

/// [`crate::simd::rows::sad_block_narrow`] with SSE4.1.
pub(in crate::simd) fn sad_block_narrow_sse41(pair: &Pair<'_>, stop: u64) -> u64 {
    checked!(sad_block_sized(pair, stop, true))
}

/// The samples of `lo` then `hi`, all under 256, as sixteen bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn bytes(lo: &[u16; 8], hi: &[u16; 8]) -> __m128i {
    _mm_packus_epi16(load_u16(lo), load_u16(hi))
}

/// The two 64-bit lanes of `v` added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn both(v: __m128i) -> u64 {
    _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64
}

/// Adds to the two 64-bit lanes of `acc` the absolute differences of the rows `s` and `a`
/// of `N` samples, or of `s` and the means of `a` and `with` rounded up as `PAVGB` rounds
/// them. Every sample is under 256, and `N` is 8 or a multiple of 16.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_bytes<const N: usize>(
    acc: __m128i,
    s: &[u16; N],
    a: &[u16; N],
    with: Option<&[u16; N]>,
) -> __m128i {
    let (ps, pa) = (s.as_chunks::<8>().0, a.as_chunks::<8>().0);
    let pw = with.map(|w| w.as_chunks::<8>().0);
    if let ([s0], [a0]) = (ps, pa) {
        // Eight samples: twice in each register, and one of the two sums taken.
        let against = match pw {
            Some([w0]) => _mm_avg_epu8(bytes(a0, a0), bytes(w0, w0)),
            _ => bytes(a0, a0),
        };
        let sums = _mm_sad_epu8(bytes(s0, s0), against);
        return _mm_add_epi64(acc, _mm_unpacklo_epi64(sums, _mm_setzero_si128()));
    }
    let pw = pw.map(|w| w.as_chunks::<2>().0);
    let pairs = ps.as_chunks::<2>().0.iter().zip(pa.as_chunks::<2>().0);
    let mut acc = acc;
    for (i, ([s0, s1], [a0, a1])) in pairs.enumerate() {
        let against = match pw.and_then(|w| w.get(i)) {
            Some([w0, w1]) => _mm_avg_epu8(bytes(a0, a1), bytes(w0, w1)),
            None => bytes(a0, a1),
        };
        acc = _mm_add_epi64(acc, _mm_sad_epu8(bytes(s0, s1), against));
    }
    acc
}

/// Adds to the four 32-bit lanes of `acc` the absolute differences of the rows `s` and `a`
/// of `N` samples of 16 bits, a multiple of 8, or of `s` and the means of `a` and `with`
/// rounded up as `PAVGW` rounds them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_words<const N: usize>(
    acc: __m128i,
    s: &[u16; N],
    a: &[u16; N],
    with: Option<&[u16; N]>,
) -> __m128i {
    let (ps, pa) = (s.as_chunks::<8>().0, a.as_chunks::<8>().0);
    let pw = with.map(|w| w.as_chunks::<8>().0);
    let mut acc = acc;
    for (i, (x, y)) in ps.iter().zip(pa).enumerate() {
        let against = match pw.and_then(|w| w.get(i)) {
            Some(w) => _mm_avg_epu16(load_u16(y), load_u16(w)),
            None => load_u16(y),
        };
        acc = add_differences(acc, load_u16(x), against);
    }
    acc
}

/// The sum for blocks of `N` samples a side, 64 at most, whose rows lie `N` samples or more
/// apart in both planes: from bytes if `BYTES`, every sample being under 256, else from
/// 16-bit lanes, whose 32-bit sums of four rows of 64 differences stay well under 2^32, so
/// that they are the rows' sums added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sized<const N: usize, const BYTES: bool>(pair: &Pair<'_>, stop: u64) -> u64 {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    // The rows the means are taken with, a row every `stride` like those of `against`.
    let mut with = match pair.mean_with {
        Some(after) => match against.get(after..) {
            Some(with) => Some(with.chunks(stride)),
            None => return 0,
        },
        None => None,
    };
    let mut against = against.chunks(stride);
    let gathered = |acc: __m128i| {
        if BYTES {
            both(acc)
        } else {
            u64::from(sum_u32x4(acc))
        }
    };
    let mut total = 0u64;
    let mut acc = _mm_setzero_si128();
    for (i, s) in block.chunks(apart).take(N).enumerate() {
        let w = match with.as_mut() {
            Some(rows) => match rows.next().and_then(|r| r.first_chunk::<N>()) {
                Some(w) => Some(w),
                None => break,
            },
            None => None,
        };
        let (Some(s), Some(a)) = (
            s.first_chunk::<N>(),
            against.next().and_then(|r| r.first_chunk::<N>()),
        ) else {
            break;
        };
        acc = if BYTES {
            add_bytes(acc, s, a, w)
        } else {
            add_words(acc, s, a, w)
        };
        if i % LOOK == LOOK - 1 {
            total += gathered(acc);
            acc = _mm_setzero_si128();
            if total >= stop {
                break;
            }
        }
    }
    total + gathered(acc)
}

/// [`crate::simd::rows::sad_block`], or [`crate::simd::rows::sad_block_narrow`] if `bytes`,
/// with SSE4.1 (its SSE2 part): the block sizes a search measures, in planes whose rows
/// don't overlap, as [`sized`] sums them, and any other block row by row.
#[target_feature(enable = "sse4.1")]
fn sad_block_sized(pair: &Pair<'_>, stop: u64, bytes: bool) -> u64 {
    if pair.block.1 < pair.n || pair.against.1 < pair.n {
        return sad_block_inner(pair, stop);
    }
    match (pair.n, bytes) {
        (8, true) => sized::<8, true>(pair, stop),
        (16, true) => sized::<16, true>(pair, stop),
        (32, true) => sized::<32, true>(pair, stop),
        (64, true) => sized::<64, true>(pair, stop),
        (8, false) => sized::<8, false>(pair, stop),
        (16, false) => sized::<16, false>(pair, stop),
        (32, false) => sized::<32, false>(pair, stop),
        (64, false) => sized::<64, false>(pair, stop),
        _ => sad_block_inner(pair, stop),
    }
}
