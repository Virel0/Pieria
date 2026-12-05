//! Decoding AC-3 audio to PCM, written from ETSI TS 102 366 v1.4.1.
//!
//! A [`Decoder`] decodes one sync frame at a time, from a raw stream, a Matroska block or an
//! MP4 sample, keeping the overlap between frames. Each [`Frame`] holds 1536 samples per
//! channel as a planar `f32` [`FloatBlock`] (`pieria_core`'s), full scale at 1, in the stream's
//! channel order, which its [`Layout`] gives. [`Options`] choose how much dynamic range control
//! to apply and whether zero-bit mantissas get dither. `docs/decisions/ac3-decoder.md` says what
//! is decoded and why; E-AC-3 isn't.

#![forbid(unsafe_code)]

mod allocation;
mod bits;
mod bsi;
mod crc;
mod decoder;
mod exponents;
mod fft;
mod imdct;
mod layout;
mod mantissa;
mod side;
mod state;
mod tables;

pub use decoder::{Decoder, FRAME_SAMPLES, FloatBlock, Frame, Options};
pub use layout::Layout;
