//! What Pieria's video encoders on the processor share, as it is the same for every codec
//! (`docs/decisions/hevc-cpu-encoder.md`): writing the bits of headers and NAL units, work that
//! threads do in a fixed order, holding a stream to a bit rate, and how pictures are given to them.

#![forbid(unsafe_code)]

pub mod bits;
pub mod chain;
pub mod picture;
pub mod rate;
