//! Decoding VP9 video on the processor, written from the VP9 Bitstream & Decoding Process
//! Specification (version 0.7), which the WebM project publishes
//! (`docs/decisions/vp9-cpu-decoder.md`).
//!
//! A [`Decoder`] takes a VP9 stream a chunk at a time, as a container holds its samples, and
//! hands on the frames it shows ([`Frame`]): NV12 at 8 bits and the same layout in 16 bits
//! above (P010 at 10 bits), each with the tag of the chunk that showed it, as the GPU decoders
//! do. Superframes, the uncompressed header and the reference slots are `pieria-headers`'.
//!
//! It decodes profiles 0 and 2: 4:2:0 at 8, 10 or 12 bits. Profiles 1 and 3 are refused as
//! unsupported.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! frame's planes, grids and coefficients are allocations within them.

#![deny(unsafe_code)]

mod adapt;
mod boolean;
mod compressed;
#[cfg(test)]
mod craft;
mod decoder;
mod error;
mod grid;
mod inter;
mod intra;
mod loopfilter;
mod output;
mod picture;
mod probs;
mod recon;
#[allow(unsafe_code)]
mod simd;
mod tables;
mod tape;
mod tile;
mod tools;
mod transform;
mod trees;
#[cfg(any(test, feature = "twins"))]
#[doc(hidden)]
pub mod twins;
mod util;

pub use decoder::{Decoder, Sink, decode_threaded, default_threads};
pub use error::DecodeError;
pub use output::{Frame, Stats};
pub use tools::Tool;
