//! Decoding HEVC video (ITU-T H.265 | ISO/IEC 23008-2) on the processor, written from the
//! 01/2026 edition of the specification, which the ITU offers free
//! (`docs/decisions/hevc-cpu-decoder.md`).
//!
//! A [`Decoder`] takes an HEVC stream a NAL unit at a time and hands on decoded frames in
//! output order ([`Frame`]): NV12 at 8 bits and P010 at 10, each with the tag of the unit its
//! first slice segment came in, as the GPU decoders do. It decodes the Main and Main 10
//! profiles: every intra mode, merge and AMVP inter prediction with temporal vectors and
//! weights, transforms of 4 to 32 samples with scaling lists, transform skip and lossless
//! coding units, PCM, the deblocking filter and sample adaptive offset, in pictures of one or
//! more slices, slice segments and tiles, with or without wavefronts. The decoded picture
//! buffer, the parameter sets and the slice segment headers are `pieria-headers`'.
//!
//! What it doesn't decode is refused as unsupported: other chroma formats and bit depths, the
//! range extensions' tools, tiles together with wavefronts, and profiles past the range
//! extensions'. Damaged slice data doesn't stop it: what a picture's slice segments didn't
//! decode is concealed from the picture before, and counted.
//!
//! [`decode_threaded`] decodes several pictures at once on worker threads, with the same frames
//! in the same order (`docs/decisions/threads.md`).
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! picture's planes and grids are allocations within them.

#![deny(unsafe_code)]

mod cabac;
#[cfg(test)]
mod craft;
mod deblock;
mod decoder;
mod error;
mod finished;
mod grid;
mod inter;
mod intra;
mod layout;
mod mvpred;
mod output;
mod picture;
mod plane;
mod residual;
mod rows;
mod sao;
mod scan;
mod scratch;
mod shared;
#[allow(unsafe_code)]
mod simd;
mod slice;
mod tools;
mod transform;
#[doc(hidden)]
pub mod twins;

pub use decoder::{Decoder, Sink, decode_threaded, default_threads};
pub use error::DecodeError;
pub use output::{Frame, Retained, Stats};
pub use tools::Tool;
