//! Decoding AV1 video on the processor, written from the AV1 Bitstream & Decoding Process
//! Specification (v1.0.0 with errata 1), which the Alliance for Open Media publishes
//! (`docs/decisions/av1-cpu-decoder.md`).
//!
//! A [`Decoder`] takes an AV1 stream a temporal unit at a time and hands on the frames it
//! shows ([`Frame`]): NV12 at 8 bits and P010 at 10, each with the tag of the unit that
//! showed it, as the GPU decoders do. The sequence and frame headers, the tile groups and
//! the reference slots are `pieria-headers`'; the specification's tables are
//! `pieria-av1-tables`'.
//!
//! What it doesn't decode is refused as unsupported: the High and Professional profiles, 12
//! bits, and large scale tile decoding.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! frame's planes and grids are allocations within them.

#![forbid(unsafe_code)]

mod block;
mod cdf;
mod consts;
#[cfg(test)]
mod craft;
mod decoder;
mod ec;
mod error;
mod frame;
mod intra;
mod output;
mod picture;
mod plane;
mod recon;
mod residual;
mod tile;
mod tools;
mod transform;
mod util;

pub use decoder::{Decoder, Sink};
pub use error::DecodeError;
pub use output::{Frame, Stats};
pub use tools::Tool;
