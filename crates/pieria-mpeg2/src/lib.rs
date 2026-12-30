//! Decoding MPEG-2 video (ITU-T H.262 | ISO/IEC 13818-2) to frames, written from the 02/2000
//! edition of the specification, which the ITU offers free (`docs/decisions/mpeg2-decoder.md`).
//!
//! A [`Decoder`] takes a video elementary stream and gives out frames in display order
//! ([`Picture`]): Main profile and the 4:2:2 profile at any level, in 4:2:0 and 4:2:2,
//! progressive and interlaced, frame and field pictures, every prediction type (frame, field,
//! dual-prime, 16 × 8), alternate scan, both quantiser scales, downloaded weighting matrices,
//! skipped macroblocks and concealment motion vectors. The inverse DCT gives Annex A's exact
//! transform (`docs/decisions/mpeg2-idct.md`). Damaged slices don't stop it: what they hide is
//! concealed and counted. MPEG-1 video, which H.262 (D.9) sets apart from MPEG-2, decodes too, but
//! for its DC-only pictures. The scalable extensions are refused as unsupported.
//!
//! [`jobs::Stream`] reads a stream the same way but decodes nothing: it hands each picture on for a
//! GPU's decoder, with the frames it predicts from and when each is shown.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): a frame's
//! planes and a picture's bytes are each one allocation.

#![deny(unsafe_code)]

mod bits;
mod block;
mod conceal;
mod decoder;
mod filler;
mod frame;
pub mod headers;
mod idct;
pub mod jobs;
mod macroblock;
mod motion;
mod mpeg1;
mod output;
pub mod parts;
mod picture;
mod predict;
mod quarter;
mod reconstruct;
mod rows;
#[allow(unsafe_code)]
mod simd;
mod slice;
mod tables;
mod threaded;
mod through;
#[doc(hidden)]
pub mod twins;
mod vlc;

pub use decoder::Decoder;
pub use headers::{ChromaFormat, Colour, PictureType, Sequence};
pub use output::{Picture, Stats};
pub use threaded::decode_threaded;

#[cfg(test)]
mod synth;
#[cfg(test)]
mod tests;
