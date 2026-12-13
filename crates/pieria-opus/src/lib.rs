//! Decoding Opus audio to PCM and encoding it, written from RFC 6716 (with the updates of RFC
//! 8251).
//!
//! A [`StreamDecoder`] decodes an Opus track as a Matroska block, an MP4 sample or an Ogg
//! packet gives it, with the header's channel mapping, pre-skip and output gain (RFC 7845), into
//! 48 kHz planar `f32` samples, full scale at 1, as a [`FloatBlock`] (`pieria_core`'s). A
//! [`Decoder`] decodes one elementary stream (RFC 6716) alone. [`packet`] reads a packet's
//! table of contents and frames. [`ogg::each_block`] decodes an Ogg file's Opus streams, and
//! [`ts`] reads Opus's framing in MPEG transport streams.
//! `docs/decisions/opus-decoder.md` says what is decoded and why.
//!
//! An [`Encoder`] encodes 48 kHz mono or stereo into CELT packets of 20 ms, and
//! [`ogg::Writer`] puts them in an Ogg file (`docs/decisions/opus-encoder.md`).
//!
//! RFC 6716 makes its reference decoder's source code the normative specification; the tables,
//! and SILK's fixed-point arithmetic, follow it, under the notice in `LICENSE-RFC6716`.

#![deny(unsafe_code)]

mod celt;
mod decoder;
pub mod encoder;
#[doc(hidden)]
pub mod fuzzing;
mod multistream;
pub mod ogg;
pub mod packet;
mod range;
mod silk;
#[allow(unsafe_code)]
mod simd;
pub mod ts;

pub use decoder::{Decoder, FloatBlock, SAMPLE_RATE};
pub use encoder::Encoder;
pub use multistream::StreamDecoder;
