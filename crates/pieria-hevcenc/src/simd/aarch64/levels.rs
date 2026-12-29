//! A sub-block's levels in the order they are coded in, with NEON.

use std::arch::aarch64::{
    uint8x16x2_t, vaddvq_u16, vandq_u16, vcombine_s16, vld1_s16, vld1q_u8, vld1q_u16, vmaxvq_u16,
    vorrq_u16, vqtbl2q_u8, vreinterpretq_s16_u8, vreinterpretq_u8_s16, vreinterpretq_u16_u8,
    vst1q_s16, vtstq_u16,
};

use crate::simd::places;

/// For each scan, where the bytes of the first eight levels and of the last are.
static PLACES: [[[u8; 16]; 2]; 3] = [places(0), places(1), places(2)];

/// The bits of the first eight levels.
static BITS: [u16; 8] = [1, 2, 4, 8, 16, 32, 64, 128];

/// [`crate::scan::gathered_twin`].
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn gathered(lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    // SAFETY: each array holds the 4 numbers read.
    let [a, b, c, d] = lines.map(|line| unsafe { vld1_s16(line.as_ptr()) });
    let [upper, lower] = [vcombine_s16(a, b), vcombine_s16(c, d)].map(|v| vreinterpretq_u8_s16(v));
    let mut out = [0; 16];
    let any = vorrq_u16(vreinterpretq_u16_u8(upper), vreinterpretq_u16_u8(lower));
    if vmaxvq_u16(any) == 0 {
        return (out, 0);
    }
    // SAFETY: the array holds the 8 numbers read.
    let bits = unsafe { vld1q_u16(BITS.as_ptr()) };
    let mut there = 0;
    let places = PLACES.get(scan).unwrap_or(&PLACES[0]);
    for (k, (to, places)) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(places)
        .enumerate()
    {
        // SAFETY: the array holds the 16 bytes read.
        let places = unsafe { vld1q_u8(places.as_ptr()) };
        let eight = vqtbl2q_u8(uint8x16x2_t(upper, lower), places);
        // SAFETY: the array takes the 8 numbers written.
        unsafe { vst1q_s16(to.as_mut_ptr(), vreinterpretq_s16_u8(eight)) };
        let eight = vreinterpretq_u16_u8(eight);
        there |= u32::from(vaddvq_u16(vandq_u16(vtstq_u16(eight, eight), bits))) << (8 * k);
    }
    (out, there)
}
