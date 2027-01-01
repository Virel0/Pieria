//! A block's sum of absolute differences of samples of 16 bits with AVX2: [`super::sized`]
//! sixteen samples at a time, for blocks 16 wide and more.

use std::arch::x86_64::{
    __m256i, _mm256_add_epi32, _mm256_avg_epu16, _mm256_loadu_si256, _mm256_or_si256,
    _mm256_setzero_si256, _mm256_storeu_si256, _mm256_subs_epu16, _mm256_unpackhi_epi16,
    _mm256_unpacklo_epi16,
};

use crate::simd::rows::{LOOK, Pair};

/// Sixteen samples as a register.
#[inline]
#[target_feature(enable = "avx2")]
fn load(v: &[u16; 16]) -> __m256i {
    // SAFETY: the array holds the 16 values read, at any alignment.
    unsafe { _mm256_loadu_si256(v.as_ptr().cast()) }
}

/// The eight 32-bit lanes of `v` added, modulo 2^32.
#[inline]
#[target_feature(enable = "avx2")]
fn sum(v: __m256i) -> u32 {
    let mut lanes = [0u32; 8];
    // SAFETY: the array holds the 8 values written.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast::<__m256i>(), v) };
    lanes.iter().fold(0u32, |a, &b| a.wrapping_add(b))
}

/// The absolute differences of the samples of `s` and of `a`, or of `a`'s means with
/// `with` rounded up, added to the 32-bit lanes of `acc` two by two.
#[inline]
#[target_feature(enable = "avx2")]
fn add_row<const N: usize>(
    mut acc: __m256i,
    s: &[u16; N],
    a: &[u16; N],
    with: Option<&[u16; N]>,
) -> __m256i {
    let with = with.map(|w| w.as_chunks::<16>().0);
    let parts = s.as_chunks::<16>().0.iter().zip(a.as_chunks::<16>().0);
    let zero = _mm256_setzero_si256();
    for (i, (x, y)) in parts.enumerate() {
        let x = load(x);
        let y = match with.and_then(|w| w.get(i)) {
            Some(w) => _mm256_avg_epu16(load(y), load(w)),
            None => load(y),
        };
        // One of the two saturating differences is the absolute difference, the other
        // zero.
        let d = _mm256_or_si256(_mm256_subs_epu16(x, y), _mm256_subs_epu16(y, x));
        let pairs = _mm256_add_epi32(
            _mm256_unpacklo_epi16(d, zero),
            _mm256_unpackhi_epi16(d, zero),
        );
        acc = _mm256_add_epi32(acc, pairs);
    }
    acc
}

/// [`crate::simd::rows::sad_block`] for blocks of `N` samples a side, a multiple of 16,
/// whose rows start at least `N` apart.
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn words<const N: usize>(pair: &Pair<'_>, stop: u64) -> u64 {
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
    let mut total = 0u64;
    let mut acc = _mm256_setzero_si256();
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
        acc = add_row(acc, s, a, w);
        if i % LOOK == LOOK - 1 {
            total += u64::from(sum(acc));
            acc = _mm256_setzero_si256();
            if total >= stop {
                break;
            }
        }
    }
    total + u64::from(sum(acc))
}
