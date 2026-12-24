//! Symbols of four with SSE4.1 (its SSE2 part).

use std::arch::x86_64::{
    _mm_add_epi16, _mm_and_si128, _mm_cmpeq_epi16, _mm_cvtsi32_si128, _mm_cvtsi64_si128,
    _mm_cvtsi128_si64, _mm_max_epu16, _mm_mulhi_epu16, _mm_set1_epi16, _mm_shufflelo_epi16,
    _mm_slli_epi16, _mm_sra_epi16, _mm_sub_epi16,
};

use super::super::symbols::{Cdf4, Four, Job, Part, part_at, rate};

/// Says the processor has SSE4.1: only [`run`] makes one.
#[derive(Debug, Clone, Copy)]
struct Sse41(());

impl Four for Sse41 {
    #[inline(always)]
    fn read(self, cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part {
        // SAFETY: the function needs SSE4.1, which the processor has where `self` exists.
        unsafe { read(cdf, window, range, adapting) }
    }
}

/// [`super::super::symbols::run`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn run<J: Job>(job: J) -> J::Out {
    job.run(Sse41(()))
}

/// [`Four::read`].
#[inline]
#[target_feature(enable = "sse4.1")]
fn read(cdf: &mut Cdf4, window: u64, range: u32, adapting: bool) -> Part {
    let [c0, c1, c2, c3, count] = cdf;
    let [a, b, c, d] = [*c0, *c1, *c2, *c3].map(u64::from);
    let old = _mm_cvtsi64_si128((a | b << 16 | c << 32 | d << 48) as i64);
    // `( ( R >> 8 ) * ( f >> 6 ) ) >> 1`, `f` being 32768 less an entry, as the high half of
    // the product of the two with their low bits zero: as no entry is 0, `f >> 6` is 511 at
    // most, and fits 7 bits further up.
    let f = _mm_sub_epi16(_mm_set1_epi16(i16::MIN), old);
    let f = _mm_and_si128(_mm_slli_epi16::<1>(f), _mm_set1_epi16(!0x7F));
    let range_high = _mm_shufflelo_epi16::<0>(_mm_cvtsi32_si128((range & 0xFF00) as i32));
    let products = _mm_mulhi_epu16(range_high, f);
    let ends = _mm_add_epi16(products, _mm_cvtsi64_si128(0x0000_0004_0008_000C));
    // All ones in the lanes from the symbol on: the first whose end `SymbolValue` reaches.
    let value = _mm_shufflelo_epi16::<0xFF>(_mm_cvtsi64_si128(window as i64));
    let from = _mm_cmpeq_epi16(_mm_max_epu16(value, ends), value);
    let at = (_mm_cvtsi128_si64(from) as u64).trailing_zeros();
    if adapting {
        let (shift, add) = rate(*count);
        let add = _mm_and_si128(from, _mm_cvtsi64_si128(add as i64));
        let step = _mm_sra_epi16(_mm_add_epi16(old, add), _mm_cvtsi32_si128(shift as i32));
        let new = _mm_cvtsi128_si64(_mm_sub_epi16(old, step)) as u64;
        [*c0, *c1, *c2, *c3] = [0, 16, 32, 48].map(|at| (new >> at) as u16);
        *count += u16::from(*count < 32);
    }
    part_at(_mm_cvtsi128_si64(ends) as u64, range, at)
}
