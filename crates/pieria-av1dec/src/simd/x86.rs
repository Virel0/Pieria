//! x86-64: SSE4.1, checked for at run time.

pub(super) mod cdef;
pub(super) mod costs;
pub(super) mod cross;
pub(super) mod deblock;
pub(super) mod interp;
pub(super) mod rows;
pub(super) mod stream;
pub(super) mod symbols;
pub(super) mod transform;

use std::arch::x86_64::{
    __m128i, _MM_HINT_T0, _mm_loadu_si128, _mm_prefetch, _mm_storeu_si128, _mm_unpackhi_epi16,
    _mm_unpacklo_epi16,
};

use super::interp::Word;

/// Whether the processor has SSE4.1.
#[inline(always)]
pub(super) fn has_sse41() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

/// That the processor has SSE4.1: nothing but asking it ([`Sse41::ask`]) makes one, as the field is
/// private to this module.
mod asked {
    #[derive(Debug, Clone, Copy)]
    pub(in crate::simd) struct Sse41(());

    impl Sse41 {
        /// Asks the processor.
        #[inline(always)]
        pub(in crate::simd) fn ask() -> Option<Self> {
            super::has_sse41().then_some(Self(()))
        }
    }
}
pub(super) use asked::Sse41;

/// Asks for the cache line that holds the start of `sample`.
#[inline(always)]
pub(super) fn ahead<T>(sample: &T) {
    // Miri has no caches to fill.
    if !cfg!(miri) {
        // SAFETY: the instruction only asks for the line `sample` is in, which is there to
        // read, and is one every x86-64 processor has.
        unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(sample).cast()) };
    }
}

/// Eight samples in the lanes of a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[u16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The lanes of a register into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(to: &mut [u16; 8], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// The first `N` numbers of `from`, zeros where it ends.
#[inline(always)]
fn first<T: Copy + Default, const N: usize>(from: &[T]) -> [T; N] {
    if let Some(all) = from.first_chunk() {
        return *all;
    }
    let mut some = [T::default(); N];
    some.iter_mut().zip(from).for_each(|(to, &v)| *to = v);
    some
}

/// Eight 16-bit numbers in a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_words<T: Word>(from: &[T]) -> __m128i {
    const { assert!(size_of::<T>() == 2) };
    let from: [T; 8] = first(from);
    // SAFETY: the array holds eight numbers of two bytes (`Word` is `u16` or `i16`), the 16
    // bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The lanes of a register into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_words(to: &mut [i16; 8], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// The first lanes of a register into `to`, eight at most.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_some(to: &mut [i16], v: __m128i) {
    let mut lanes = [0i16; 8];
    if let Some(all) = to.first_chunk_mut() {
        store_words(all, v);
    } else {
        store_words(&mut lanes, v);
        to.iter_mut().zip(lanes).for_each(|(to, v)| *to = v);
    }
}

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
