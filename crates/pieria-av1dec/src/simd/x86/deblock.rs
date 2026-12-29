//! The loop filter's lanes with SSE4.1.
//!
//! The functions of the traits can't ask for the instructions themselves, so each calls one
//! that does. That is sound because every value of the type holds what only asking the
//! processor makes, [`Sse41`].

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_cmpgt_epi16, _mm_cvtepu8_epi16,
    _mm_cvtsi32_si128, _mm_loadl_epi64, _mm_max_epi16, _mm_min_epi16, _mm_movemask_epi8,
    _mm_packus_epi16, _mm_set1_epi16, _mm_srai_epi16, _mm_storel_epi64, _mm_sub_epi16,
    _mm_unpacklo_epi16, _mm_unpacklo_epi32,
};

use super::{Sse41, load, store, transposed};
use crate::deblock::lines::{Eight, Job, Lanes, eight, put_eight};
use crate::picture::Either;
use crate::plane::Sample;

/// Eight samples of 8 bits in the lanes of a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, and the load needs no alignment.
    _mm_cvtepu8_epi16(unsafe { _mm_loadl_epi64(from.as_ptr().cast()) })
}

/// The low 8 bits of each lane of a register into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_bytes(to: &mut [u8; 8], v: __m128i) {
    let low = _mm_and_si128(v, _mm_set1_epi16(0xFF));
    // SAFETY: the array holds the 8 bytes written, and the store needs no alignment.
    unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), _mm_packus_epi16(low, low)) }
}

/// `a` in the lower four lanes and `b` in the upper.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(a: u16, b: u16) -> __m128i {
    let both = _mm_cvtsi32_si128((u32::from(a) | u32::from(b) << 16) as i32);
    let pairs = _mm_unpacklo_epi16(both, both);
    _mm_unpacklo_epi32(pairs, pairs)
}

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
    fn halves(has: Sse41, a: u16, b: u16) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { halves(a, b) }, has)
    }

    #[inline(always)]
    fn store(self) -> [u16; 8] {
        let mut to = [0; 8];
        // SAFETY: as in `splat`.
        unsafe { store(&mut to, self.0) };
        to
    }

    #[inline(always)]
    fn take<T: Sample>(has: Sse41, row: &[T]) -> Self {
        // SAFETY: as in `splat`.
        let whole = match T::either(row) {
            Either::Bytes(row) => row.first_chunk().map(|row| unsafe { load_bytes(row) }),
            Either::Words(row) => row.first_chunk().map(|row| unsafe { load(row) }),
        };
        whole.map_or_else(|| Self::load(has, &eight(row)), |row| Self(row, has))
    }

    #[inline(always)]
    fn give<T: Sample>(self, row: &mut [T]) {
        // SAFETY: as in `splat`.
        let whole = match T::either_mut(row) {
            Either::Bytes(row) => row
                .first_chunk_mut()
                .map(|row| unsafe { store_bytes(row, self.0) }),
            Either::Words(row) => row
                .first_chunk_mut()
                .map(|row| unsafe { store(row, self.0) }),
        };
        if whole.is_none() {
            put_eight(row, self.store());
        }
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let [Self(_, has), ..] = rows;
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(|row| Self(row, has))
    }
}
