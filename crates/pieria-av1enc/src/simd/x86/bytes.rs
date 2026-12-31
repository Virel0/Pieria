//! A block's sum of absolute differences from bytes: `PSADBW` over sixteen at a time, and
//! with AVX2 over thirty-two for blocks that wide.

use std::arch::x86_64::{
    __m128i, __m256i, _mm_add_epi64, _mm_avg_epu8, _mm_cvtsi128_si64, _mm_loadl_epi64,
    _mm_loadu_si128, _mm_sad_epu8, _mm_setzero_si128, _mm_unpackhi_epi64, _mm256_add_epi64,
    _mm256_avg_epu8, _mm256_castsi256_si128, _mm256_extracti128_si256, _mm256_loadu_si256,
    _mm256_sad_epu8, _mm256_setzero_si256,
};

use crate::simd::bytes::{Held, Pair, sad_twin};
use crate::simd::rows::LOOK;

/// [`crate::simd::bytes::sad`] with SSE4.1, and if `wide` with AVX2 where the processor
/// has it.
pub(in crate::simd) fn sad_bytes(pair: &Pair<'_>, stop: u64, wide: bool) -> u64 {
    if wide && pair.n >= 32 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor was just found to have AVX2, all the function needs.
        return unsafe { sad_avx2(pair, stop) };
    }
    checked!(sad_sse41(pair, stop))
}

/// Sixteen bytes as a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(v: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, at any alignment.
    unsafe { _mm_loadu_si128(v.as_ptr().cast()) }
}

/// Eight bytes in the low half of a register, zeros above.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_half(v: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, at any alignment.
    unsafe { _mm_loadl_epi64(v.as_ptr().cast()) }
}

/// Thirty-two bytes as a register.
#[inline]
#[target_feature(enable = "avx2")]
fn load_wide(v: &[u8; 32]) -> __m256i {
    // SAFETY: the array holds the 32 bytes read, at any alignment.
    unsafe { _mm256_loadu_si256(v.as_ptr().cast()) }
}

/// The two 64-bit lanes of `v` added.
#[inline]
#[target_feature(enable = "sse4.1")]
fn both(v: __m128i) -> u64 {
    _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64
}

/// The rows of the two sides of `pair` and those the means are taken with (the other
/// side's own where none are), each checked once to be there; none if a side ends early.
#[inline]
fn held<'a, const N: usize>(pair: &Pair<'a>) -> Option<[Held<'a, N>; 3]> {
    let ((block, apart), (against, stride)) = (pair.block, pair.against);
    let with = against.get(pair.mean_with.unwrap_or(0)..)?;
    Some([
        Held::new(block, apart, N)?,
        Held::new(against, stride, N)?,
        Held::new(with, stride, N)?,
    ])
}

/// [`crate::simd::bytes::sad`] for blocks of `N` bytes a side, 8 or a multiple of 16.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sized<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
    let Some([block, against, with]) = held::<N>(pair) else {
        return sad_twin(pair, stop);
    };
    let mean = pair.mean_with.is_some();
    let mut total = 0u64;
    for first in (0..N).step_by(LOOK) {
        let mut acc = _mm_setzero_si128();
        for i in first..first + LOOK {
            let (s, a, w) = (block.row(i), against.row(i), with.row(i));
            if let (Some(s), Some(a), Some(w), 8) = (
                s.first_chunk::<8>(),
                a.first_chunk::<8>(),
                w.first_chunk::<8>(),
                N,
            ) {
                let a = match mean {
                    true => _mm_avg_epu8(load_half(a), load_half(w)),
                    false => load_half(a),
                };
                acc = _mm_add_epi64(acc, _mm_sad_epu8(load_half(s), a));
            }
            let parts = s.as_chunks::<16>().0.iter().zip(a.as_chunks::<16>().0);
            for ((x, y), w) in parts.zip(w.as_chunks::<16>().0) {
                let y = match mean {
                    true => _mm_avg_epu8(load(y), load(w)),
                    false => load(y),
                };
                acc = _mm_add_epi64(acc, _mm_sad_epu8(load(x), y));
            }
        }
        total += both(acc);
        if total >= stop {
            break;
        }
    }
    total
}

/// [`sized`] thirty-two bytes at a time, for `N` of 32 or 64.
#[inline]
#[target_feature(enable = "avx2")]
fn sized_wide<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
    let Some([block, against, with]) = held::<N>(pair) else {
        return sad_twin(pair, stop);
    };
    let mean = pair.mean_with.is_some();
    let gathered = |acc: __m256i| {
        let halves = _mm_add_epi64(
            _mm256_castsi256_si128(acc),
            _mm256_extracti128_si256::<1>(acc),
        );
        _mm_cvtsi128_si64(_mm_add_epi64(halves, _mm_unpackhi_epi64(halves, halves))) as u64
    };
    let mut total = 0u64;
    for first in (0..N).step_by(LOOK) {
        let mut acc = _mm256_setzero_si256();
        for i in first..first + LOOK {
            let (s, a, w) = (block.row(i), against.row(i), with.row(i));
            let parts = s.as_chunks::<32>().0.iter().zip(a.as_chunks::<32>().0);
            for ((x, y), w) in parts.zip(w.as_chunks::<32>().0) {
                let y = match mean {
                    true => _mm256_avg_epu8(load_wide(y), load_wide(w)),
                    false => load_wide(y),
                };
                acc = _mm256_add_epi64(acc, _mm256_sad_epu8(load_wide(x), y));
            }
        }
        total += gathered(acc);
        if total >= stop {
            break;
        }
    }
    total
}

/// Whether the rows of `pair` are apart enough on both sides not to overlap, and the means'
/// rows are there at all.
fn apart(pair: &Pair<'_>) -> bool {
    let with = pair
        .mean_with
        .is_none_or(|after| after <= pair.against.0.len());
    pair.block.1 >= pair.n && pair.against.1 >= pair.n && with
}

/// [`crate::simd::bytes::sad`] with SSE4.1 (its SSE2 part), for the block sizes a search
/// measures; any other block is summed as the twin sums it.
#[target_feature(enable = "sse4.1")]
fn sad_sse41(pair: &Pair<'_>, stop: u64) -> u64 {
    match (pair.n, apart(pair)) {
        (8, true) => sized::<8>(pair, stop),
        (16, true) => sized::<16>(pair, stop),
        (32, true) => sized::<32>(pair, stop),
        (64, true) => sized::<64>(pair, stop),
        _ => sad_twin(pair, stop),
    }
}

/// [`crate::simd::bytes::sad`] with AVX2, for blocks of 32 and 64 bytes a side.
#[target_feature(enable = "avx2")]
fn sad_avx2(pair: &Pair<'_>, stop: u64) -> u64 {
    match (pair.n, apart(pair)) {
        (32, true) => sized_wide::<32>(pair, stop),
        (64, true) => sized_wide::<64>(pair, stop),
        _ => sad_twin(pair, stop),
    }
}
