//! Decoding H.264 video (ITU-T H.264 | ISO/IEC 14496-10) on the processor, written from the
//! 2024 edition of the specification, which the ITU offers free
//! (`docs/decisions/h264-cpu-decoder.md`).
//!
//! The decoder comes in parts. So far: what every macroblock is rebuilt with (the bit reader and
//! its Exp-Golomb codes, the scans and quantisation tables, scaling and the inverse transforms,
//! intra prediction), CAVLC's residual blocks, the macroblock types, and the picture-wide grids
//! macroblocks leave for their neighbours. The macroblock layer and the decoder come next.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "the macroblock layer and the decoder that use these come in the next parts"
)]

mod bits;
mod cavlc;
mod error;
mod intra;
mod mbtype;
mod picture;
mod tables;
mod transform;

pub use error::DecodeError;
