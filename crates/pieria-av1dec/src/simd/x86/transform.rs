//! The lanes of the inverse transforms with SSE4.1.
//!
//! The functions of the trait can't ask for the instructions themselves, so each calls one
//! that does. That is sound because the two types exist only within [`narrow`] and [`wide`],
//! which [`super::super::transform`] calls where the processor has SSE4.1.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_adds_epi16, _mm_cvtepi16_epi32, _mm_cvtsi32_si128,
    _mm_loadl_epi64, _mm_loadu_si128, _mm_madd_epi16, _mm_max_epi16, _mm_max_epi32, _mm_min_epi16,
    _mm_min_epi32, _mm_mulhrs_epi16, _mm_mullo_epi16, _mm_mullo_epi32, _mm_packs_epi32,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_sll_epi16, _mm_sll_epi32, _mm_sra_epi16,
    _mm_sra_epi32, _mm_srai_epi16, _mm_srai_epi32, _mm_storel_epi64, _mm_storeu_si128,
    _mm_sub_epi16, _mm_sub_epi32, _mm_subs_epi16, _mm_unpackhi_epi16, _mm_unpackhi_epi64,
    _mm_unpacklo_epi16,
};

use super::super::transform::Job;
use super::{first, load, store, transposed};
use crate::plane::Sample;
use crate::transform::lanes::SINPI;
use crate::transform::steps::{Held, Kind, Lanes, inverse};

mod eight;
mod four;

/// [`super::super::transform::narrow`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn narrow<J: Job>(job: J) {
    job.run::<Eight>();
}

/// [`super::super::transform::wide`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn wide<J: Job>(job: J) {
    job.run::<Four>();
}

/// [`inverse`] compiled for the instructions.
#[target_feature(enable = "sse4.1")]
fn inverse_with<V: Lanes>(kind: Kind, n: u32, end: usize, t: &mut [V; 64], held: Held) {
    inverse(kind, n, end, t, held);
}

/// The functions of [`Lanes`], each the one of the same name in `$with`.
macro_rules! lanes {
    ($with:ident) => {
        #[inline(always)]
        fn from_coefs(from: &[i32]) -> Self {
            // SAFETY: SSE4.1 is there where the type is used.
            unsafe { $with::from_coefs(from) }
        }

        #[inline(always)]
        fn from_mids(from: &[i16]) -> Self {
            // SAFETY: as above.
            unsafe { $with::from_mids(from) }
        }

        #[inline(always)]
        fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self) {
            // SAFETY: as above.
            unsafe { $with::rotated(self, other, cos, sin) }
        }

        #[inline(always)]
        fn scaled(self, by: i32) -> Self {
            // SAFETY: as above.
            unsafe { $with::scaled(self, by) }
        }

        #[inline(always)]
        fn sum_difference(self, other: Self, held: Held) -> (Self, Self) {
            // SAFETY: as above.
            unsafe { $with::sum_difference(self, other, held) }
        }

        #[inline(always)]
        fn negated(self) -> Self {
            // SAFETY: as above.
            unsafe { $with::negated(self) }
        }

        #[inline(always)]
        fn shifted(self, by: u32) -> Self {
            // SAFETY: as above.
            unsafe { $with::shifted(self, by) }
        }

        #[inline(always)]
        fn adst4(t: [Self; 4]) -> [Self; 4] {
            // SAFETY: as above.
            unsafe { $with::adst4(t) }
        }

        #[inline(always)]
        fn inverse(kind: Kind, n: u32, end: usize, t: &mut [Self; 64], held: Held) {
            // SAFETY: as above.
            unsafe { inverse_with(kind, n, end, t, held) }
        }

        #[inline(always)]
        fn put_mids(t: &[Self], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
            // SAFETY: as above.
            unsafe { $with::put_mids(t, reversed, shift, mids, stride) }
        }

        #[inline(always)]
        fn add_to<T: Sample>(self, samples: &mut [T], max: u16) {
            // SAFETY: as above.
            unsafe { $with::add_to(self, samples, max) }
        }
    };
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
struct Eight(__m128i);

/// Four lanes of 32 bits.
#[derive(Debug, Clone, Copy)]
struct Four(__m128i);

impl Default for Eight {
    #[inline(always)]
    fn default() -> Self {
        // SAFETY: as in `lanes!`.
        Self(unsafe { zero() })
    }
}

impl Default for Four {
    #[inline(always)]
    fn default() -> Self {
        // SAFETY: as in `lanes!`.
        Self(unsafe { zero() })
    }
}

impl Lanes for Eight {
    const COUNT: usize = 8;
    lanes!(eight);
}

impl Lanes for Four {
    const COUNT: usize = 4;
    lanes!(four);
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn zero() -> __m128i {
    _mm_setzero_si128()
}

/// Four numbers of 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_four(from: &[i32; 4]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Eight numbers of 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_eight(from: &[i16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Four numbers of 16 bits in the low lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_half(from: &[i16; 4]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, and the load needs no alignment.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

/// The eight lanes of 16 bits into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_eight(to: &mut [i16; 8], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// The low four lanes of 16 bits into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_half(to: &mut [i16; 4], v: __m128i) {
    // SAFETY: the array holds the 8 bytes written, and the store needs no alignment.
    unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), v) }
}

/// `Round2( x, 12 )` of four lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn round12(x: __m128i) -> __m128i {
    _mm_srai_epi32::<12>(_mm_add_epi32(x, _mm_set1_epi32(1 << 11)))
}

/// `a` and `b` by turns, for `_mm_madd_epi16`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(a: i32, b: i32) -> __m128i {
    _mm_set1_epi32(a & 0xFFFF | b << 16)
}

/// Adds `v` to the `N` samples, eight at most, held to `max`. A sum past 16 bits is held to
/// them, which is past `max` too.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_residual<T: Sample, const N: usize>(samples: &mut [T; N], v: __m128i, max: u16) {
    let mut lanes = [0u16; 8];
    lanes
        .iter_mut()
        .zip(&*samples)
        .for_each(|(l, &s)| *l = s.into());
    let sum = _mm_adds_epi16(load(&lanes), v);
    let held = _mm_min_epi16(_mm_max_epi16(sum, zero()), _mm_set1_epi16(max as i16));
    store(&mut lanes, held);
    samples
        .iter_mut()
        .zip(lanes)
        .for_each(|(s, l)| *s = T::narrow(l as i16));
}

/// [`add_residual`] to samples of any number.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_some<T: Sample, const N: usize>(samples: &mut [T], v: __m128i, max: u16) {
    if let Some(samples) = samples.first_chunk_mut::<N>() {
        return add_residual(samples, v, max);
    }
    let mut some = first::<T, 8>(samples);
    add_residual(&mut some, v, max);
    samples.iter_mut().zip(some).for_each(|(s, v)| *s = v);
}
