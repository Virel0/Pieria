//! Sixteen lanes of a byte each with NEON ([`Bytes`]).

use std::arch::aarch64::{
    uint8x16_t, vabdq_u8, vaddq_s8, vandq_u8, vbicq_u8, vbslq_u8, vceqzq_u8, vcombine_u8,
    vdupq_n_s8, vdupq_n_u8, veorq_u8, vget_high_u8, vget_low_u8, vgetq_lane_u32, vld1_u8, vld1q_u8,
    vmaxq_u8, vmaxvq_u8, vmovl_u8, vorrq_u8, vqaddq_s8, vqaddq_u8, vqsubq_s8, vqsubq_u8,
    vreinterpretq_s8_u8, vreinterpretq_s16_u16, vreinterpretq_u8_s8, vreinterpretq_u8_s16,
    vreinterpretq_u32_u8, vshrq_n_s8, vshrq_n_u8, vst1_u8, vst1q_u8, vuzp1q_u8, vzip1q_u8,
    vzip2q_u8,
};

use super::{Neon, Words};
use crate::simd::bytes::Bytes;

/// Sixteen lanes of a byte.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sixteen(uint8x16_t, Neon);

impl Sixteen {
    /// The lanes as numbers with a sign, changed by `f`.
    #[inline(always)]
    fn signed(
        self,
        other: Self,
        f: unsafe fn(
            std::arch::aarch64::int8x16_t,
            std::arch::aarch64::int8x16_t,
        ) -> std::arch::aarch64::int8x16_t,
    ) -> Self {
        // SAFETY: `self.1` says the processor has NEON, which is all `f` needs.
        Self(
            unsafe {
                vreinterpretq_u8_s8(f(vreinterpretq_s8_u8(self.0), vreinterpretq_s8_u8(other.0)))
            },
            self.1,
        )
    }
}

impl Bytes for Sixteen {
    type Has = Neon;
    type Half = Words;

    #[inline(always)]
    fn splat(has: Neon, v: u8) -> Self {
        // SAFETY: `has` says the processor has NEON.
        Self(unsafe { vdupq_n_u8(v) }, has)
    }

    #[inline(always)]
    fn load(has: Neon, from: &[u8; 16]) -> Self {
        // SAFETY: `has` says the processor has NEON, and the array holds the 16 bytes read.
        Self(unsafe { vld1q_u8(from.as_ptr()) }, has)
    }

    #[inline(always)]
    fn store(self, to: &mut [u8; 16]) {
        // SAFETY: as in `splat`, and the array holds the 16 bytes written.
        unsafe { vst1q_u8(to.as_mut_ptr(), self.0) }
    }

    #[inline(always)]
    fn two(has: Neon, low: &[u8; 8], high: &[u8; 8]) -> Self {
        // SAFETY: `has` says the processor has NEON, and each array holds the 8 bytes read.
        Self(
            unsafe { vcombine_u8(vld1_u8(low.as_ptr()), vld1_u8(high.as_ptr())) },
            has,
        )
    }

    #[inline(always)]
    fn store_two(self, low: &mut [u8; 8], high: &mut [u8; 8]) {
        // SAFETY: as in `splat`, and each array holds the 8 bytes written.
        unsafe {
            vst1_u8(low.as_mut_ptr(), vget_low_u8(self.0));
            vst1_u8(high.as_mut_ptr(), vget_high_u8(self.0));
        }
    }

    #[inline(always)]
    fn fours(self) -> [[u8; 4]; 4] {
        // SAFETY: as in `splat`.
        let fours = unsafe {
            let fours = vreinterpretq_u32_u8(self.0);
            [
                vgetq_lane_u32::<0>(fours),
                vgetq_lane_u32::<1>(fours),
                vgetq_lane_u32::<2>(fours),
                vgetq_lane_u32::<3>(fours),
            ]
        };
        fours.map(u32::to_ne_bytes)
    }

    #[inline(always)]
    fn mixed(self, other: Self) -> [Self; 2] {
        // SAFETY: as in `splat`.
        let first = unsafe { vzip1q_u8(self.0, other.0) };
        // SAFETY: as in `splat`.
        let second = unsafe { vzip2q_u8(self.0, other.0) };
        [Self(first, self.1), Self(second, self.1)]
    }

    #[inline(always)]
    fn apart(self, other: Self) -> Self {
        // Miri doesn't run the instruction: the same distance in two steps, there.
        if cfg!(miri) {
            return self.over(other).or(other.over(self));
        }
        // SAFETY: as in `splat`.
        Self(unsafe { vabdq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn most(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vmaxq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn over(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vqsubq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn none(self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vceqzq_u8(self.0) }, self.1)
    }

    #[inline(always)]
    fn plus_capped(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vqaddq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn halved(self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vshrq_n_u8::<1>(self.0) }, self.1)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vandq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn without(self, mask: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vbicq_u8(self.0, mask.0) }, self.1)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vorrq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn differing(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { veorq_u8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { vbslq_u8(mask.0, self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { vmaxvq_u8(self.0) != 0 }
    }

    #[inline(always)]
    fn signed_plus(self, other: Self) -> Self {
        self.signed(other, vqaddq_s8)
    }

    #[inline(always)]
    fn signed_minus(self, other: Self) -> Self {
        self.signed(other, vqsubq_s8)
    }

    #[inline(always)]
    fn signed_eighth(self) -> Self {
        // SAFETY: as in `splat`.
        let shifted = unsafe { vshrq_n_s8::<3>(vreinterpretq_s8_u8(self.0)) };
        // SAFETY: as in `splat`.
        Self(unsafe { vreinterpretq_u8_s8(shifted) }, self.1)
    }

    #[inline(always)]
    fn signed_half_up(self) -> Self {
        // SAFETY: as in `splat`.
        let up = unsafe { vaddq_s8(vreinterpretq_s8_u8(self.0), vdupq_n_s8(1)) };
        // SAFETY: as in `splat`.
        Self(unsafe { vreinterpretq_u8_s8(vshrq_n_s8::<1>(up)) }, self.1)
    }

    #[inline(always)]
    fn halves(self) -> [Words; 2] {
        // SAFETY: as in `splat`.
        let low = unsafe { vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(self.0))) };
        // SAFETY: as in `splat`.
        let high = unsafe { vreinterpretq_s16_u16(vmovl_u8(vget_high_u8(self.0))) };
        [Words(low, self.1), Words(high, self.1)]
    }

    #[inline(always)]
    fn joined([low, high]: [Words; 2]) -> Self {
        // SAFETY: `low.1` says the processor has NEON.
        let both = unsafe { vuzp1q_u8(vreinterpretq_u8_s16(low.0), vreinterpretq_u8_s16(high.0)) };
        Self(both, low.1)
    }
}
