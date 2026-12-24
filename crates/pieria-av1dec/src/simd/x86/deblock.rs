//! The loop filter's lanes with SSE4.1.
//!
//! The functions of the traits can't ask for the instructions themselves, so each calls one
//! that does. That is sound because every value of the type holds what only asking the
//! processor makes, [`Sse41`].

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_cmpgt_epi16, _mm_max_epi16,
    _mm_min_epi16, _mm_movemask_epi8, _mm_set1_epi16, _mm_srai_epi16, _mm_sub_epi16,
};

use super::{Sse41, load, store, transposed};
use crate::deblock::lines::{Eight, Job, Lanes};

/// [`super::super::deblock::run`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn run<J: Job>(job: J, has: Sse41) {
    job.run::<Words>(has);
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
struct Words(__m128i, Sse41);

impl Lanes for Words {
    type Has = Sse41;

    #[inline(always)]
    fn has(self) -> Sse41 {
        self.1
    }

    #[inline(always)]
    fn splat(has: Sse41, v: i16) -> Self {
        // SAFETY: the function needs SSE4.1 at most, which `has` says the processor has, here
        // and in the functions below that of `self`.
        Self(unsafe { _mm_set1_epi16(v) }, has)
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_add_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_sub_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn larger(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_max_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn smaller(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_min_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn halved<const BY: i32>(self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_srai_epi16::<BY>(self.0) }, self.1)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_and_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn cleared(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_andnot_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn exceeds(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_cmpgt_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { _mm_movemask_epi8(self.0) != 0 }
    }
}

impl Eight for Words {
    #[inline(always)]
    fn load(has: Sse41, from: &[u16; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load(from) }, has)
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
        let [Self(_, has), ..] = rows;
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(|row| Self(row, has))
    }
}
