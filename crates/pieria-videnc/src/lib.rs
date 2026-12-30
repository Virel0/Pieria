//! What Pieria's video encoders on the processor share, as it is the same for every codec
//! (`docs/decisions/hevc-cpu-encoder.md`): writing the bits of headers and NAL units, work that
//! threads do in a fixed order, holding a stream to a bit rate, how pictures are given to them,
//! and what a stream says of their colours.

#![forbid(unsafe_code)]

pub mod bits;
pub mod chain;
pub mod picture;
pub mod rate;
pub mod signal;
