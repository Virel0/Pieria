//! The loop filter's lanes with SSE4.1.
//!
//! The functions of the traits can't ask for the instructions themselves, so each calls one
//! that does. That is sound because the type exists only within [`run`], which
//! [`super::super::deblock`] calls where the processor has SSE4.1.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_cmpgt_epi16, _mm_max_epi16,
    _mm_min_epi16, _mm_movemask_epi8, _mm_set1_epi16, _mm_srai_epi16, _mm_sub_epi16,
};

use super::{load, store, transposed};
use crate::deblock::lines::{Eight, Job, Lanes};

/// [`super::super::deblock::run`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn run<J: Job>(job: J) {
    job.run::<Words>();
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
struct Words(__m128i);

impl Lanes for Words {
    #[inline(always)]
    fn splat(v: i16) -> Self {
        // SAFETY: SSE4.1 is there where the type is used, here and below.
        Self(unsafe { _mm_set1_epi16(v) })
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_add_epi16(self.0, other.0) })
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_sub_epi16(self.0, other.0) })
    }

    #[inline(always)]
    fn larger(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_max_epi16(self.0, other.0) })
    }

    #[inline(always)]
    fn smaller(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_min_epi16(self.0, other.0) })
    }

    #[inline(always)]
    fn halved<const BY: i32>(self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_srai_epi16::<BY>(self.0) })
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_and_si128(self.0, other.0) })
    }

    #[inline(always)]
    fn cleared(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_andnot_si128(self.0, other.0) })
    }

    #[inline(always)]
    fn exceeds(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_cmpgt_epi16(self.0, other.0) })
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { _mm_movemask_epi8(self.0) != 0 }
    }
}

impl Eight for Words {
    #[inline(always)]
    fn load(from: &[u16; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load(from) })
    }

    #[inline(always)]
    fn store(self) -> [u16; 8] {
        let mut to = [0; 8];
        // SAFETY: as in `splat`.
        unsafe { store(&mut to, self.0) };
        to
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(Self)
    }
}
