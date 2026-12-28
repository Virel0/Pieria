//! What Pieria's video encoders on the processor share, as it is the same for every codec
//! (`docs/decisions/hevc-cpu-encoder.md`): writing the bits of headers and NAL units, work that
//! threads do in a fixed order, and holding a stream to a bit rate.

#![forbid(unsafe_code)]

pub mod bits;
pub mod chain;
pub mod rate;
