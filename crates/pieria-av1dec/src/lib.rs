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
//! It decodes the Main profile, 4:2:0 and monochrome at 8 or 10 bits: every partition, intra
//! mode, palette and transform, intra block copy, every reference frame and compound mode,
//! the motion field's temporal candidates, overlapped and warped motion, reference frames of
//! another size, segments and tiles; then the deblocking filter, CDEF, superres and loop
//! restoration. Film grain is added to the frames handed on unless
//! [`Decoder::set_film_grain`] says otherwise. A tile whose data breaks off is concealed and
//! counted, and a reference frame the stream never held predicts grey.
//!
//! [`decode_threaded`] gives a decoder whose frames decode on worker threads, several at once,
//! with the same frames, stats and errors; [`default_threads`] says on how many.
//!
//! What it doesn't decode is refused as unsupported: the High and Professional profiles, 12
//! bits, large scale tile decoding, and operating points with several spatial layers.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each
//! frame's planes and grids are allocations within them.

#![deny(unsafe_code)]

mod block;
mod cdef;
mod cdf;
mod conform;
mod consts;
#[cfg(test)]
mod craft;
mod deblock;
mod decoder;
mod ec;
mod error;
mod finished;
mod frame;
mod grain;
mod inter;
mod intra;
mod motion_field;
mod mvpred;
mod output;
mod painter;
mod picture;
mod plane;
mod pool;
mod recon;
mod residual;
mod restore;
#[allow(unsafe_code)]
mod shared;
#[allow(unsafe_code)]
mod simd;
mod superres;
mod tape;
mod tile;
mod tools;
mod transform;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;
mod util;

pub use decoder::{Decoder, Sink, Wanted, decode_threaded, default_threads};
pub use error::DecodeError;
pub use output::{Frame, Stats};
pub use tools::Tool;
