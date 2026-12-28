//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

pub(super) mod cdef;
pub(super) mod costs;
pub(super) mod cross;
pub(super) mod deblock;
pub(super) mod interp;
pub(super) mod symbols;
pub(super) mod transform;

use std::arch::aarch64::{
    int16x8_t, uint16x8_t, vld1q_u16, vreinterpretq_s16_u64, vreinterpretq_u32_s16,
    vreinterpretq_u64_u32, vst1q_u16, vtrn1q_s16, vtrn1q_u32, vtrn1q_u64, vtrn2q_s16, vtrn2q_u32,
    vtrn2q_u64,
};

/// Whether the processor has NEON.
#[inline(always)]
pub(super) fn has_neon() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

/// That the processor has NEON: nothing but asking it ([`Neon::ask`]) makes one, as the field is
/// private to this module.
mod asked {
    #[derive(Debug, Clone, Copy)]
    pub(in crate::simd) struct Neon(());

    impl Neon {
        /// Asks the processor.
        #[inline(always)]
        pub(in crate::simd) fn ask() -> Option<Self> {
            super::has_neon().then_some(Self(()))
        }
    }
}
pub(super) use asked::Neon;

/// Eight samples in the lanes of a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(from: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u16(from.as_ptr()) }
}

/// The lanes of a register into `to`.
#[inline]
#[target_feature(enable = "neon")]
fn store(to: &mut [u16; 8], v: uint16x8_t) {
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u16(to.as_mut_ptr(), v) }
}

/// Eight rows turned into the eight columns.
#[inline]
#[target_feature(enable = "neon")]
fn transposed([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    // Pairs of rows by turns, then pairs of those, then halves.
    let two = |x, y| [vtrn1q_s16(x, y), vtrn2q_s16(x, y)].map(|v| vreinterpretq_u32_s16(v));
    let ([ab, ab1], [cd, cd1]) = (two(a, b), two(c, d));
    let ([ef, ef1], [gh, gh1]) = (two(e, f), two(g, h));
    let four = |x, y| [vtrn1q_u32(x, y), vtrn2q_u32(x, y)].map(|v| vreinterpretq_u64_u32(v));
    let ([p0, p2], [p1, p3]) = (four(ab, cd), four(ab1, cd1));
    let ([q0, q2], [q1, q3]) = (four(ef, gh), four(ef1, gh1));
    let whole = |x, y| [vtrn1q_u64(x, y), vtrn2q_u64(x, y)].map(|v| vreinterpretq_s16_u64(v));
    let ([r0, r4], [r1, r5]) = (whole(p0, q0), whole(p1, q1));
    let ([r2, r6], [r3, r7]) = (whole(p2, q2), whole(p3, q3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}
