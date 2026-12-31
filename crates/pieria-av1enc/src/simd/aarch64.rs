//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

mod deblock;
pub(super) use deblock::deblock_eight;

/// Calls `f` after the caller checked NEON; each function below is compiled for it.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::levels` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

mod bytes;
pub(super) use bytes::sad_bytes;
mod cdef;
mod cdef_bytes;
mod rows;
pub(super) use rows::{sad_block, sad_block_narrow};
mod taps;
mod three;
pub(super) use taps::{
    along_bytes as taps_along_bytes, down as taps_down, down_bytes as taps_down_bytes,
};
pub(super) use three::three;

/// [`super::cdef::filter_block`] on aarch64, for blocks of 4 × 4 and 8 × 8 that the window
/// holds.
pub(super) fn cdef_block(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    neon!(cdef::block::<false>(block, taps, out));
}

/// [`super::cdef::filter_block_edged`] on aarch64, for blocks of 4 × 4 and 8 × 8 that the
/// window holds.
pub(super) fn cdef_block_edged(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    neon!(cdef::block::<true>(block, taps, out));
}

/// [`super::cdef::bytes::filter_block`] on aarch64, for taps its vector code takes.
pub(super) fn cdef_bytes(
    block: &super::cdef::bytes::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u8; 8]; 8],
) {
    neon!(cdef_bytes::block(block, taps, out));
}
