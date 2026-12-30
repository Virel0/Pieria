//! x86-64: SSE4.1, checked for at run time.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_add_epi32, _mm_and_si128, _mm_andnot_si128,
    _mm_cmpgt_epi16, _mm_cvtepi16_epi32, _mm_cvtepu8_epi16, _mm_cvtsi32_si128, _mm_loadl_epi64,
    _mm_loadu_si128, _mm_madd_epi16, _mm_max_epi16, _mm_min_epi16, _mm_or_si128, _mm_packus_epi16,
    _mm_set1_epi16, _mm_set1_epi32, _mm_setr_epi8, _mm_shuffle_epi8, _mm_sra_epi16, _mm_sra_epi32,
    _mm_srl_epi16, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi16, _mm_sub_epi32,
    _mm_test_all_ones, _mm_testz_si128, _mm_unpackhi_epi16, _mm_unpackhi_epi64, _mm_unpacklo_epi16,
    _mm_unpacklo_epi64,
};

pub(crate) mod bytes;
pub(super) mod stream;
pub(crate) mod taps;

#[cfg(any(test, feature = "twins"))]
use super::Work;
use super::{Both, Job, Lanes};
use crate::transform::num::Num;

/// That the processor has SSE4.1: nothing but asking it ([`Sse41::ask`]) makes one, as the
/// field is private to this module.
mod asked {
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct Sse41(());

    impl Sse41 {
        /// Asks the processor.
        #[inline(always)]
        pub(crate) fn ask() -> Option<Self> {
            std::arch::is_x86_feature_detected!("sse4.1").then_some(Self(()))
        }
    }
}

pub(crate) use asked::Sse41;

/// [`super::run`].
#[target_feature(enable = "sse4.1")]
pub(super) fn run<J: Job>(job: J, has: Sse41) {
    job.run::<Words>(has);
}

/// Eight lanes of 16 bits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Words(__m128i, Sse41);

/// Eight rows turned into the eight columns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn transposed([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let two = |x, y| [_mm_unpacklo_epi16(x, y), _mm_unpackhi_epi16(x, y)];
    let ([ae, ae1], [bf, bf1]) = (two(a, e), two(b, f));
    let ([cg, cg1], [dh, dh1]) = (two(c, g), two(d, h));
    let ([p0, p1], [q0, q1]) = (two(ae, cg), two(bf, dh));
    let ([p2, p3], [q2, q3]) = (two(ae1, cg1), two(bf1, dh1));
    let ([r0, r1], [r2, r3]) = (two(p0, q0), two(p1, q1));
    let ([r4, r5], [r6, r7]) = (two(p2, q2), two(p3, q3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, and the load needs no alignment.
    _mm_cvtepu8_epi16(unsafe { _mm_loadl_epi64(from.as_ptr().cast()) })
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load_words(from: &[u16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store_bytes(v: __m128i) -> [u8; 8] {
    let mut to = [0; 8];
    // The lanes hold samples of 8 bits, which the pack keeps.
    let packed = _mm_packus_epi16(v, v);
    // SAFETY: the array holds the 8 bytes written, and the store needs no alignment.
    unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), packed) };
    to
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store_words(v: __m128i) -> [u16; 8] {
    let mut to = [0; 8];
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) };
    to
}

impl Lanes for Words {
    type Has = Sse41;
    type Sixteen = bytes::Sixteen;

    #[inline(always)]
    fn splat(has: Sse41, v: i16) -> Self {
        // SAFETY: the function needs SSE4.1, which `has` says the processor has, here and
        // in the functions below that of `self`.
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
    fn apart(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_abs_epi16(self.minus(other).0) }, self.1)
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
    fn shr(self, n: u32) -> Self {
        // SAFETY: as in `splat`.
        Self(
            unsafe { _mm_sra_epi16(self.0, _mm_cvtsi32_si128(n as i32)) },
            self.1,
        )
    }

    #[inline(always)]
    fn shr_unsigned(self, n: u32) -> Self {
        // SAFETY: as in `splat`.
        Self(
            unsafe { _mm_srl_epi16(self.0, _mm_cvtsi32_si128(n as i32)) },
            self.1,
        )
    }

    #[inline(always)]
    fn above(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_cmpgt_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_and_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_or_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        // The instruction that picks bytes takes a small processor several times as long as
        // these three.
        // SAFETY: as in `splat`.
        let rest = Self(unsafe { _mm_andnot_si128(mask.0, other.0) }, self.1);
        self.and(mask).or(rest)
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { _mm_testz_si128(self.0, self.0) == 0 }
    }

    #[inline(always)]
    fn all(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { _mm_test_all_ones(self.0) == 1 }
    }

    #[inline(always)]
    fn from_bytes(has: Sse41, from: &[u8; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load_bytes(from) }, has)
    }

    #[inline(always)]
    fn from_words(has: Sse41, from: &[u16; 8]) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { load_words(from) }, has)
    }

    #[inline(always)]
    fn bytes(self) -> [u8; 8] {
        // SAFETY: as in `splat`.
        unsafe { store_bytes(self.0) }
    }

    #[inline(always)]
    fn words(self) -> [u16; 8] {
        // SAFETY: as in `splat`.
        unsafe { store_words(self.0) }
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let has = rows[0].1;
        // SAFETY: as in `splat`.
        unsafe { transposed(rows.map(|row| row.0)) }.map(|column| Self(column, has))
    }

    #[inline(always)]
    fn within<J: Job>(has: Sse41, job: J) {
        // SAFETY: the function needs SSE4.1, which `has` says the processor has.
        unsafe { run(job, has) }
    }
}

/// [`super::work`].
#[cfg(any(test, feature = "twins"))]
#[target_feature(enable = "sse4.1")]
pub(super) fn work<W: Work>(work: W, has: Sse41) {
    work.run::<Words>(has);
}

/// The low 16 bits of each of two registers' four numbers of 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn low_words(low: __m128i, high: __m128i) -> __m128i {
    let pick = _mm_setr_epi8(0, 1, 4, 5, 8, 9, 12, 13, -1, -1, -1, -1, -1, -1, -1, -1);
    _mm_unpacklo_epi64(_mm_shuffle_epi8(low, pick), _mm_shuffle_epi8(high, pick))
}

impl Num for Words {
    type Has = Sse41;
    type Wide = [__m128i; 2];
    const LANES: usize = 8;

    #[inline(always)]
    fn splat(has: Sse41, value: i32) -> Self {
        // SAFETY: the function needs SSE4.1, which `has` says the processor has, here and
        // in the functions below that of `self`.
        Self(unsafe { _mm_set1_epi16(value as i16) }, has)
    }

    #[inline(always)]
    fn load(has: Sse41, from: &[i32]) -> Self {
        let mut eight = [0i32; 8];
        eight.iter_mut().zip(from).for_each(|(lane, &v)| *lane = v);
        let [low, high] = *eight.as_chunks::<4>().0 else {
            return <Self as Num>::splat(has, 0);
        };
        // SAFETY: as in `splat`; each array holds the 16 bytes read, and the loads need no
        // alignment.
        let narrowed = unsafe {
            low_words(
                _mm_loadu_si128(low.as_ptr().cast()),
                _mm_loadu_si128(high.as_ptr().cast()),
            )
        };
        Self(narrowed, has)
    }

    #[inline(always)]
    fn store(self, to: &mut [i32]) {
        let mut eight = [0i32; 8];
        if let [low, high] = eight.as_chunks_mut::<4>().0 {
            // SAFETY: as in `splat`; each array holds the 16 bytes written, and the stores
            // need no alignment.
            unsafe {
                _mm_storeu_si128(low.as_mut_ptr().cast(), _mm_cvtepi16_epi32(self.0));
                let upper = _mm_unpackhi_epi64(self.0, self.0);
                _mm_storeu_si128(high.as_mut_ptr().cast(), _mm_cvtepi16_epi32(upper));
            }
        }
        to.iter_mut().zip(eight).for_each(|(slot, v)| *slot = v);
    }

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_add_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_sub_epi16(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn shift(self, n: u32) -> Self {
        Lanes::shr(self, n)
    }

    #[inline(always)]
    fn madd(self, other: Self, c: i32, d: i32) -> [__m128i; 2] {
        // Each pair of a lane of `self` and one of `other`, times the pair of factors.
        let factors = ((d as u32 & 0xFFFF) << 16 | (c as u32 & 0xFFFF)) as i32;
        // SAFETY: as in `splat`.
        unsafe {
            let factors = _mm_set1_epi32(factors);
            [
                _mm_madd_epi16(_mm_unpacklo_epi16(self.0, other.0), factors),
                _mm_madd_epi16(_mm_unpackhi_epi16(self.0, other.0), factors),
            ]
        }
    }

    #[inline(always)]
    fn wide_add([a, b]: [__m128i; 2], [c, d]: [__m128i; 2]) -> [__m128i; 2] {
        // SAFETY: a wide number comes from `madd` alone, whose `self` says the processor
        // has SSE4.1.
        unsafe { [_mm_add_epi32(a, c), _mm_add_epi32(b, d)] }
    }

    #[inline(always)]
    fn wide_sub([a, b]: [__m128i; 2], [c, d]: [__m128i; 2]) -> [__m128i; 2] {
        // SAFETY: as in `wide_add`.
        unsafe { [_mm_sub_epi32(a, c), _mm_sub_epi32(b, d)] }
    }

    #[inline(always)]
    fn narrow(has: Sse41, [low, high]: [__m128i; 2]) -> Self {
        // SAFETY: as in `splat`. The sum wraps and the narrowing keeps the low bits, as
        // the arrays do.
        let narrowed = unsafe {
            let round = _mm_set1_epi32(1 << 13);
            let shift = _mm_cvtsi32_si128(14);
            low_words(
                _mm_sra_epi32(_mm_add_epi32(low, round), shift),
                _mm_sra_epi32(_mm_add_epi32(high, round), shift),
            )
        };
        Self(narrowed, has)
    }
}

/// [`super::both`].
#[target_feature(enable = "sse4.1")]
pub(super) fn both<B: Both>(work: B, has: Sse41) {
    work.run::<Words>(has);
}
