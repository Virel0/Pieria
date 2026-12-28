//! A picture's rows written out past the processor's caches ([`super::super::stream`]). Other
//! threads see such stores in order only after a fence, which both functions here end with.

use std::arch::x86_64::{
    __m128i, _mm_cvtsi32_si128, _mm_loadl_epi64, _mm_loadu_si128, _mm_sfence, _mm_sll_epi16,
    _mm_storeu_si128, _mm_stream_si128, _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};

use super::super::stream::{Rows, paired_rest, plain_rest};
use crate::picture::Either;
use crate::plane::Sample;

/// Bytes in a line of the processor's caches.
const CACHE_LINE: usize = 64;

/// Stores `v` at `to`, past the caches if `past` and `to` lies on a register's place. The
/// caller fences before it returns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put(to: &mut [u8; 16], v: __m128i, past: bool) {
    let place = to.as_mut_ptr().cast::<__m128i>();
    // Miri doesn't know the instruction.
    if past && place.is_aligned() && !cfg!(miri) {
        // SAFETY: the store writes the 16 bytes of the array, which starts at a multiple of 16
        // as just checked.
        unsafe { _mm_stream_si128(place, v) };
    } else {
        // SAFETY: the store writes the 16 bytes of the array, and needs no alignment.
        unsafe { _mm_storeu_si128(place, v) };
    }
}

/// Orders the stores [`put`] made before whatever this thread does next.
#[inline]
#[target_feature(enable = "sse4.1")]
fn fence() {
    // Nor does Miri know this one, and there the stores were ordinary ones.
    if !cfg!(miri) {
        _mm_sfence();
    }
}

/// Which registers of `to` lie in cache lines that `to` fills whole: the few bytes at its ends
/// share theirs with others, written before or after.
#[inline(always)]
fn past(to: &[u8]) -> std::ops::Range<usize> {
    let before = to.as_ptr().addr().wrapping_neg() % CACHE_LINE;
    let whole = to.len().saturating_sub(before) / CACHE_LINE * CACHE_LINE;
    before.div_ceil(16)..(before + whole) / 16
}

/// Eight bytes in the low half of a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn half(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, and the load needs no alignment.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

/// Sixteen bytes, or eight numbers of 16 bits: `N` of `T`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn whole<T: Sample, const N: usize>(from: &[T; N]) -> __m128i {
    const { assert!(size_of::<[T; N]>() == 16) };
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// [`super::super::stream::plain`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn plain<T: Sample>(from: &[T], rows: Rows, to: &mut [u8]) {
    let shift = _mm_cvtsi32_si128(rows.up as i32);
    for (to, from) in rows.across::<T>(to, 1).zip(rows.of(from)) {
        let past = past(to);
        let registers = to.as_chunks_mut::<16>().0.iter_mut().enumerate();
        let done = match T::either(from) {
            Either::Bytes(from) => {
                let from = from.as_chunks::<16>().0;
                for ((i, to), from) in registers.zip(from) {
                    put(to, whole(from), past.contains(&i));
                }
                from.len() * 16
            }
            Either::Words(from) => {
                let from = from.as_chunks::<8>().0;
                for ((i, to), from) in registers.zip(from) {
                    put(to, _mm_sll_epi16(whole(from), shift), past.contains(&i));
                }
                from.len() * 8
            }
        };
        plain_rest(from, rows.up, to, done);
    }
    fence();
}

/// [`super::super::stream::paired`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn paired<T: Sample>(u: &[T], v: &[T], rows: Rows, to: &mut [u8]) {
    let shift = _mm_cvtsi32_si128(rows.up as i32);
    let from = rows.of(u).zip(rows.of(v));
    for (to, (u, v)) in rows.across::<T>(to, 2).zip(from) {
        let past = past(to);
        let done = match (T::either(u), T::either(v)) {
            (Either::Bytes(u), Either::Bytes(v)) => {
                let both = u.as_chunks::<8>().0.iter().zip(v.as_chunks::<8>().0);
                let count = both.len() * 8;
                let registers = to.as_chunks_mut::<16>().0.iter_mut().enumerate();
                for ((i, to), (u, v)) in registers.zip(both) {
                    put(to, _mm_unpacklo_epi8(half(u), half(v)), past.contains(&i));
                }
                count
            }
            (Either::Words(u), Either::Words(v)) => {
                let both = u.as_chunks::<8>().0.iter().zip(v.as_chunks::<8>().0);
                let count = both.len() * 8;
                let registers = to.as_chunks_mut::<16>().0.as_chunks_mut::<2>().0;
                for ((i, [a, b]), (u, v)) in registers.iter_mut().enumerate().zip(both) {
                    let [u, v] = [u, v].map(|s| _mm_sll_epi16(whole(s), shift));
                    put(a, _mm_unpacklo_epi16(u, v), past.contains(&(2 * i)));
                    put(b, _mm_unpackhi_epi16(u, v), past.contains(&(2 * i + 1)));
                }
                count
            }
            _ => 0,
        };
        paired_rest(u, v, rows.up, to, done);
    }
    fence();
}
