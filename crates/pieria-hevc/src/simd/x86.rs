//! x86-64: SSE4.1, and the SSSE3 below it, checked for at run time.

use std::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_set1_epi32, _mm_storeu_si128};

mod interp;
mod stage;

pub(super) use interp::{across_bytes, across_words, down_bytes, down_words};
pub(super) use stage::stage;

/// Whether the processor has SSE4.1.
#[inline(always)]
pub(super) fn has_sse41() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

/// Eight 16-bit numbers from an array of eight.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(v: &[i16; 8]) -> __m128i {
    // SAFETY: the load reads the 16 bytes of an array of 8 numbers of 2.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// Eight 16-bit numbers as an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn unload(v: __m128i) -> [i16; 8] {
    let mut out = [0i16; 8];
    // SAFETY: the store writes the 16 bytes of an array of 8 numbers of 2.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) };
    out
}

/// `a` and `b` side by side in every pair of 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(a: i16, b: i16) -> __m128i {
    _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16)
}

/// Writes the numbers of `low` and then `high` to `out`, as many as it takes: 2, 4, 8 or 16.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put<const L: usize>(out: &mut [i16; L], low: __m128i, high: __m128i) {
    let mut from = [low, high].into_iter();
    let (eights, rest) = out.as_chunks_mut::<8>();
    for (out, v) in eights.iter_mut().zip(from.by_ref()) {
        *out = unload(v);
    }
    let [a, b, c, d, ..] = unload(low);
    match rest {
        [o0, o1, o2, o3] => (*o0, *o1, *o2, *o3) = (a, b, c, d),
        [o0, o1] => (*o0, *o1) = (a, b),
        _ => {}
    }
}

/// The `N` numbers of `line` from `at` on, zeros past its end: a vector takes whole registers,
/// and at a plane's end fewer samples may be left than fill one.
#[inline(always)]
fn first<T: Copy + Default, const N: usize>(line: &[T], at: usize) -> [T; N] {
    let rest = line.get(at..).unwrap_or_default();
    match rest.first_chunk::<N>() {
        Some(a) => *a,
        None => part(rest),
    }
}

/// `rest`, of fewer than `N` numbers, and zeros after them.
#[cold]
fn part<T: Copy + Default, const N: usize>(rest: &[T]) -> [T; N] {
    let mut out = [T::default(); N];
    for (o, &s) in out.iter_mut().zip(rest) {
        *o = s;
    }
    out
}

/// A 16-bit number an interpolation filter reads: a sample of 10 bits, or what the first of
/// two filters left.
pub(super) trait Word: Copy + Default {
    /// Eight of them as signed numbers, which samples of 10 bits are too.
    fn signed(v: [Self; 8]) -> [i16; 8];
}

impl Word for u16 {
    #[inline(always)]
    fn signed(v: [Self; 8]) -> [i16; 8] {
        v.map(|v| v as i16)
    }
}

impl Word for i16 {
    #[inline(always)]
    fn signed(v: [Self; 8]) -> [i16; 8] {
        v
    }
}
