//! Decoding H.264 video (ITU-T H.264 | ISO/IEC 14496-10) on the processor, written from the
//! 2024 edition of the specification, which the ITU offers free
//! (`docs/decisions/h264-cpu-decoder.md`).
//!
//! A [`Decoder`] takes an H.264 stream a NAL unit at a time and hands on decoded frames in
//! output order ([`Frame`]), as NV12 at 8 bits, each with the tag of the unit its first slice
//! came in, as the GPU decoders do. It decodes the Constrained Baseline, Baseline, Main and
//! High profiles at 4:2:0 and 8 bits, in frames, MBAFF frames and field pictures (PAFF), a
//! frame's two fields woven into one frame handed on: CAVLC and CABAC, intra 4x4, 8x8
//! and 16x16 prediction, inter prediction from several references with B pictures, direct
//! prediction spatial and temporal, weighted prediction explicit and implicit, scaling
//! matrices and the 8x8 transform, and the deblocking filter. The decoded picture buffer, the
//! parameter sets and the slice headers are `pieria-headers`'.
//!
//! What it doesn't decode is refused as unsupported: the
//! High 10, 4:2:2 and 4:4:4 profiles and their formats, monochrome, slice groups, data
//! partitioning, and SP and SI slices. Damaged slice data doesn't stop it: what a slice didn't
//! decode is concealed from the last reference picture, and counted.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! picture's planes and grids are allocations within them.

#![deny(unsafe_code)]

mod bits;
mod cabac;
mod cavlc;
mod deblock;
mod decoder;
mod direct;
mod error;
mod frame;
mod inter;
mod intra;
mod layer;
mod mbtype;
mod mc;
mod mvpred;
mod neighbours;
mod output;
mod picture;
mod recon;
mod residual;
mod rows;
mod sample;
#[allow(unsafe_code)]
mod simd;
mod slice;
mod store;
mod tables;
mod transform;
#[doc(hidden)]
pub mod twins;
mod weights;

pub use decoder::{Decoder, Sink, decode_threaded, default_threads};
pub use error::DecodeError;
pub use output::{Frame, Stats};

#[cfg(test)]
mod tests;
