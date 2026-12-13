//! Decoding H.264 video (ITU-T H.264 | ISO/IEC 14496-10) on the processor, written from the
//! 2024 edition of the specification, which the ITU offers free
//! (`docs/decisions/h264-cpu-decoder.md`).
//!
//! A [`Decoder`] takes an H.264 stream a NAL unit at a time and hands on decoded frames in
//! output order ([`Frame`]), as NV12 at 8 bits, each with the tag of the unit its first slice
//! came in, as the GPU decoders do. The decoder comes in parts; this one decodes CAVLC streams of
//! the Constrained Baseline, Baseline, Main and High profiles in progressive frames at 4:2:0 and
//! 8 bits: intra and inter prediction from several references with B pictures, direct
//! prediction spatial and temporal, weighted prediction, the 8x8 transform, scaling matrices
//! and the deblocking filter. The
//! decoded picture buffer, the parameter sets and the slice headers are `pieria-headers'`.
//! Everything else is refused as unsupported. Damaged slice data doesn't stop it: what a slice
//! didn't decode is concealed from the last reference picture, and counted.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! picture's planes and grids are allocations within them.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "parts the decoder's next part uses, such as CABAC's end of data"
)]

mod bits;
mod cavlc;
mod deblock;
mod decoder;
mod direct;
mod error;
mod inter;
mod intra;
mod layer;
mod mbtype;
mod mc;
mod mvpred;
mod output;
mod picture;
mod recon;
mod residual;
mod slice;
mod store;
mod tables;
mod transform;
mod weights;

pub use decoder::{Decoder, Sink};
pub use error::DecodeError;
pub use output::{Frame, Stats};

#[cfg(test)]
mod tests;
