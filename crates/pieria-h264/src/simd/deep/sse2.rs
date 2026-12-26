//! The instructions the kernels for samples above 8 bits are written with, on x86-64: SSE2.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_adds_epi16, _mm_and_si128, _mm_andnot_si128,
    _mm_avg_epu16, _mm_cmplt_epi16, _mm_cvtsi32_si128, _mm_loadl_epi64, _mm_loadu_si128,
    _mm_madd_epi16, _mm_max_epi16, _mm_min_epi16, _mm_movemask_epi8, _mm_mullo_epi16, _mm_or_si128,
    _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_slli_epi16, _mm_sra_epi32, _mm_srai_epi16,
    _mm_srli_epi16, _mm_storeu_si128, _mm_sub_epi16, _mm_subs_epu16, _mm_unpackhi_epi16,
    _mm_unpackhi_epi32, _mm_unpackhi_epi64, _mm_unpacklo_epi16, _mm_unpacklo_epi32,
    _mm_unpacklo_epi64,
};

use crate::sample::Deep;
pub(super) use crate::simd::x86::{idct4, idct8};

/// 8 lanes of 16 bits.
pub(super) type V = __m128i;

/// 4 lanes of 32 bits, signed.
pub(super) type Wide = __m128i;

/// Functions of vectors to vectors, `$body` an instruction or two.
macro_rules! ops {
    ($($(#[$doc:meta])* $name:ident $(<$N:ident>)? ($($a:ident: $A:ty),*) -> $R:ty = $body:expr;)*) => {
        $($(#[$doc])*
        #[inline]
        #[target_feature(enable = "sse2")]
        pub(super) fn $name$(<const $N: i32>)?($($a: $A),*) -> $R {
            $body
        })*
    };
}

ops! {
    /// Every lane `v`.
    splat(v: u16) -> V = _mm_set1_epi16(v.cast_signed());
    /// Every lane `v`.
    splat_wide(v: i32) -> Wide = _mm_set1_epi32(v);
    /// `a + b`, going round.
    add(a: V, b: V) -> V = _mm_add_epi16(a, b);
    /// `a - b`, going round.
    sub(a: V, b: V) -> V = _mm_sub_epi16(a, b);
    /// `a + b` of signed lanes, kept within 16 bits.
    add_signed(a: V, b: V) -> V = _mm_adds_epi16(a, b);
    /// `a * b`, going round.
    times(a: V, b: u16) -> V = _mm_mullo_epi16(a, _mm_set1_epi16(b.cast_signed()));
    /// `a << N`.
    shl<N>(a: V) -> V = _mm_slli_epi16::<N>(a);
    /// `a >> N`, unsigned.
    shr<N>(a: V) -> V = _mm_srli_epi16::<N>(a);
    /// `a >> N`, signed.
    sar<N>(a: V) -> V = _mm_srai_epi16::<N>(a);
    /// The lesser, signed.
    min(a: V, b: V) -> V = _mm_min_epi16(a, b);
    /// The greater, signed.
    max(a: V, b: V) -> V = _mm_max_epi16(a, b);
    /// The mean, rounded up, unsigned.
    mean(a: V, b: V) -> V = _mm_avg_epu16(a, b);
    /// How far apart, unsigned: one of the two differences is 0, kept from going below it.
    apart(a: V, b: V) -> V = _mm_or_si128(_mm_subs_epu16(a, b), _mm_subs_epu16(b, a));
    /// All ones where `a < b`, signed, else 0.
    less(a: V, b: V) -> V = _mm_cmplt_epi16(a, b);
    /// The bits both have.
    and(a: V, b: V) -> V = _mm_and_si128(a, b);
    /// `a` where `mask` is all ones, `b` where it is 0.
    select(mask: V, a: V, b: V) -> V =
        _mm_or_si128(_mm_and_si128(mask, a), _mm_andnot_si128(mask, b));
    /// Whether any lane of a mask, each all ones or 0, isn't 0.
    any(a: V) -> bool = _mm_movemask_epi8(a) != 0;
    /// The low lanes of `a` and `b` by turns.
    low16(a: V, b: V) -> V = _mm_unpacklo_epi16(a, b);
    /// The high lanes of `a` and `b` by turns.
    high16(a: V, b: V) -> V = _mm_unpackhi_epi16(a, b);
    /// The low pairs of lanes of `a` and `b` by turns.
    low32(a: V, b: V) -> V = _mm_unpacklo_epi32(a, b);
    /// The high pairs of lanes of `a` and `b` by turns.
    high32(a: V, b: V) -> V = _mm_unpackhi_epi32(a, b);
    /// The low half of `a`, then `b`'s.
    low64(a: V, b: V) -> V = _mm_unpacklo_epi64(a, b);
    /// The high half of `a`, then `b`'s.
    high64(a: V, b: V) -> V = _mm_unpackhi_epi64(a, b);
    /// `a + b`.
    add_wide(a: Wide, b: Wide) -> Wide = _mm_add_epi32(a, b);
    /// `a >> by`, signed.
    sar_wide(a: Wide, by: i32) -> Wide = _mm_sra_epi32(a, _mm_cvtsi32_si128(by));
    /// `a`'s lanes then `b`'s, each kept within 16 bits, signed.
    narrow(a: Wide, b: Wide) -> V = _mm_packs_epi32(a, b);
}

/// `a * m + b * n` of signed lanes: the low four, then the high four.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn products(a: V, b: V, [m, n]: [i16; 2]) -> [Wide; 2] {
    let by = _mm_unpacklo_epi16(_mm_set1_epi16(m), _mm_set1_epi16(n));
    [
        _mm_madd_epi16(_mm_unpacklo_epi16(a, b), by),
        _mm_madd_epi16(_mm_unpackhi_epi16(a, b), by),
    ]
}

/// Eight samples.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn load<const B: u32>(s: &[Deep<B>; 8]) -> V {
    // SAFETY: the load reads the 16 bytes of an array of 8 `u16`s (`Deep` is
    // `repr(transparent)`), at any alignment.
    unsafe { _mm_loadu_si128(s.as_ptr().cast::<__m128i>()) }
}

/// Four samples, zeros after them.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn load4<const B: u32>(s: &[Deep<B>; 4]) -> V {
    // SAFETY: as for `load`, the 8 bytes of 4.
    unsafe { _mm_loadl_epi64(s.as_ptr().cast::<__m128i>()) }
}

/// Eight signed numbers.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn load_signed(s: &[i16; 8]) -> V {
    // SAFETY: the load reads the 16 bytes of an array of 8 `i16`s, at any alignment.
    unsafe { _mm_loadu_si128(s.as_ptr().cast::<__m128i>()) }
}

/// The lanes as samples, which they are.
#[inline]
#[target_feature(enable = "sse2")]
pub(super) fn store<const B: u32>(v: V) -> [Deep<B>; 8] {
    let mut s = [Deep(0); 8];
    // SAFETY: the store writes the 16 bytes of an array of 8 `u16`s, at any alignment.
    unsafe { _mm_storeu_si128(s.as_mut_ptr().cast::<__m128i>(), v) };
    s
}
