//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

pub(super) mod cdef;
pub(super) mod costs;
pub(super) mod interp;
pub(super) mod symbols;

use std::arch::aarch64::{uint16x8_t, vld1q_u16, vst1q_u16};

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
