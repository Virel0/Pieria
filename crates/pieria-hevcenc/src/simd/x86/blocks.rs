//! Sums over whole blocks with SSE4.1: what a prediction leaves of a block after a Hadamard
//! transform, and absolute differences.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_add_epi32, _mm_add_epi64, _mm_avg_epu16,
    _mm_cvtepu8_epi16, _mm_cvtsi128_si32, _mm_loadl_epi64, _mm_loadu_si128, _mm_madd_epi16,
    _mm_max_epi16, _mm_sad_epu8, _mm_set1_epi16, _mm_setzero_si128, _mm_sub_epi16,
    _mm_unpackhi_epi64,
};

use super::{total, turned};
use crate::pixels::Lines;
use crate::simd::rows::Rows;

/// Eight bytes as 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn bytes(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read.
    _mm_cvtepu8_epi16(unsafe { _mm_loadl_epi64(from.as_ptr().cast()) })
}

/// Eight samples of two bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn words(from: &[u16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The first two of the three steps of the Hadamard transform of eight lines, lane by lane: what
/// is left is the sum and the difference of each two that follow each other.
#[inline]
#[target_feature(enable = "sse4.1")]
fn two_steps([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let both = |a, b| (_mm_add_epi16(a, b), _mm_sub_epi16(a, b));
    let ((a, e), (b, f), (c, g), (d, h)) = (both(a, e), both(b, f), both(c, g), both(d, h));
    let ((a, c), (b, d), (e, g), (f, h)) = (both(a, c), both(b, d), both(e, g), both(f, h));
    [a, b, c, d, e, f, g, h]
}

/// The sum of the magnitudes of the Hadamard transform of eight lines of differences of samples
/// of up to 10 bits. Those come to at most 32,736 a lane before the last step, so 16 bits hold
/// them, and the last step is left out: the magnitudes of a sum and a difference together are
/// twice the larger magnitude of the two numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn hadamard(lines: [__m128i; 8]) -> u32 {
    let [a, b, c, d, e, f, g, h] = two_steps(lines);
    let both = |a, b| [_mm_add_epi16(a, b), _mm_sub_epi16(a, b)];
    let ([a, b], [c, d], [e, f], [g, h]) = (both(a, b), both(c, d), both(e, f), both(g, h));
    let ones = _mm_set1_epi16(1);
    let mut sum = _mm_setzero_si128();
    for [a, b] in two_steps(turned([a, b, c, d, e, f, g, h]))
        .as_chunks::<2>()
        .0
    {
        let larger = _mm_max_epi16(_mm_abs_epi16(*a), _mm_abs_epi16(*b));
        sum = _mm_add_epi32(sum, _mm_madd_epi16(larger, ones));
    }
    2 * total(sum) as u32
}

/// [`crate::pixels::left_twin`] of bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn left_bytes(source: Lines<'_, u8>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    left(source, means, n, |eight| bytes(eight))
}

/// [`crate::pixels::left_twin`] of samples of two bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn left_words(source: Lines<'_, u16>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    left(source, means, n, |eight| words(eight))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn left<S: Copy>(
    source: Lines<'_, S>,
    means: [Lines<'_, u16>; 2],
    n: usize,
    sample: impl Fn(&[S; 8]) -> __m128i,
) -> [u32; 2] {
    match n {
        16 => left_by::<S, 16>(source, means, n, sample),
        32 => left_by::<S, 32>(source, means, n, sample),
        64 => left_by::<S, 64>(source, means, n, sample),
        _ => left_by::<S, 8>(source, means, n, sample),
    }
}

/// The same by bands of eight rows of `W` samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn left_by<S: Copy, const W: usize>(
    source: Lines<'_, S>,
    [a, b]: [Lines<'_, u16>; 2],
    n: usize,
    sample: impl Fn(&[S; 8]) -> __m128i,
) -> [u32; 2] {
    let one = a.same(b);
    let (mut sum, mut most) = (0, 0);
    for y in (0..n).step_by(8) {
        let rows = (
            Rows::<_, W, 8>::of(source, [0, y]),
            Rows::<_, W, 8>::of(a, [0, y]),
            Rows::<_, W, 8>::of(b, [0, y]),
        );
        let (Some(source), Some(a), Some(b)) = rows else {
            continue;
        };
        for x in 0..W / 8 {
            let part = |rows: &Rows<'_, u16, W, 8>, k| {
                let part = rows.row(k).as_chunks().0.get(x);
                part.map_or(_mm_setzero_si128(), |part| words(part))
            };
            let less = |k, mean| {
                let source = source.row(k).as_chunks().0.get(x);
                source.map_or(mean, |source| _mm_sub_epi16(sample(source), mean))
            };
            let part = if one {
                hadamard(std::array::from_fn(|k| less(k, part(&a, k))))
            } else {
                hadamard(std::array::from_fn(|k| {
                    less(k, _mm_avg_epu16(part(&a, k), part(&b, k)))
                }))
            };
            sum += part;
            most = most.max(part);
        }
    }
    [sum, most]
}

/// The two halves of `v` added up, which fit 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(v: __m128i) -> u32 {
    _mm_cvtsi128_si32(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u32
}

/// [`crate::pixels::sad_twin`] of bytes, for blocks 8, 16, 32 or 64 across.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sad(a: Lines<'_, u8>, b: Lines<'_, u8>, [n, high]: [usize; 2], most: u64) -> u32 {
    match n {
        8 => sad_by::<8>(a, b, high, most, |a, b| {
            // SAFETY: the arrays hold the 8 bytes read.
            let load = |v: &[u8; 8]| unsafe { _mm_loadl_epi64(v.as_ptr().cast()) };
            _mm_sad_epu8(load(a), load(b))
        }),
        16 => sad_by::<16>(a, b, high, most, |a, b| sixteens(a, b)),
        32 => sad_by::<32>(a, b, high, most, |a, b| sixteens(a, b)),
        _ => sad_by::<64>(a, b, high, most, |a, b| sixteens(a, b)),
    }
}

/// The absolute differences of two lines of a multiple of sixteen bytes, in two sums.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sixteens<const N: usize>(a: &[u8; N], b: &[u8; N]) -> __m128i {
    // SAFETY: the arrays hold the 16 bytes read.
    let load = |v: &[u8; 16]| unsafe { _mm_loadu_si128(v.as_ptr().cast()) };
    let pairs = a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0);
    pairs.fold(_mm_setzero_si128(), |sum, (a, b)| {
        _mm_add_epi64(sum, _mm_sad_epu8(load(a), load(b)))
    })
}

/// Eight lines at a time, by `line`, until the sum is past `most`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sad_by<const N: usize>(
    a: Lines<'_, u8>,
    b: Lines<'_, u8>,
    high: usize,
    most: u64,
    line: impl Fn(&[u8; N], &[u8; N]) -> __m128i,
) -> u32 {
    let mut sum = 0;
    let mut y = 0;
    while y < high {
        let mut some = _mm_setzero_si128();
        let eight = (
            Rows::<_, N, 8>::of(a, [0, y]),
            Rows::<_, N, 8>::of(b, [0, y]),
        );
        if let (8.., (Some(a), Some(b))) = (high - y, eight) {
            for k in 0..8 {
                some = _mm_add_epi64(some, line(a.row(k), b.row(k)));
            }
        } else {
            for (a, b) in a.iter().zip(b.iter()).take(high).skip(y).take(8) {
                if let (Some(a), Some(b)) = (a.first_chunk(), b.first_chunk()) {
                    some = _mm_add_epi64(some, line(a, b));
                }
            }
        }
        sum += halves(some);
        y += 8;
        if u64::from(sum) > most {
            break;
        }
    }
    sum
}

/// [`crate::pixels::squares_twin`] of bytes, for blocks of multiples of 8.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn squares(from: Lines<'_, u8>, other: Lines<'_, u16>, n: usize) -> u64 {
    let square = |a: __m128i, b: __m128i| {
        let d = _mm_sub_epi16(a, b);
        _mm_madd_epi16(d, d)
    };
    // 64x64 differences of bytes come to 28 bits at most.
    let mut sum = _mm_setzero_si128();
    for (from, other) in from.iter().zip(other.iter()).take(n) {
        let (from, other) = (from.get(..n), other.get(..n));
        let (from, other) = (from.unwrap_or_default(), other.unwrap_or_default());
        for (from, other) in from.as_chunks().0.iter().zip(other.as_chunks().0) {
            sum = _mm_add_epi32(sum, square(bytes(from), words(other)));
        }
    }
    u64::from(total(sum) as u32)
}
