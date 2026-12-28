//! What Pieria's video encoders on the processor share, as it is the same for every codec
//! (`docs/decisions/hevc-cpu-encoder.md`): writing the bits of headers and NAL units, and work
//! that threads do in a fixed order.

#![forbid(unsafe_code)]

pub mod bits;
pub mod chain;
