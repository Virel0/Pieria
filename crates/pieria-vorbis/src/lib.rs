//! Decoding Vorbis audio to PCM, written from Xiph's Vorbis I specification.
//!
//! A [`Decoder`] takes a stream's three header packets (identification, comment and setup), from
//! Ogg's first three packets or Matroska's `A_VORBIS` codec private data ([`split_xiph`],
//! [`Decoder::from_codec_private`]), then decodes its audio packets one at a time: every floor
//! type (0 and 1), residue type (0, 1 and 2), codebook lookup type (1 and 2), channel coupling
//! and block size switch the specification defines. Each packet gives a planar `f32`
//! [`FloatBlock`] (`pieria_core`'s), full scale at 1, in the channel order Vorbis I (4.3.9)
//! defines. [`ogg::each_block`] decodes a whole Ogg file, trimmed by its granule positions,
//! its packets on several threads where the host allows.
//! `docs/decisions/vorbis-decoder.md` says what is decoded and why.

#![deny(unsafe_code)]

mod bits;
mod codebook;
mod decoder;
mod fft;
mod floor;
mod floor0;
mod imdct;
mod lengths;
pub mod ogg;
mod residue;
mod setup;
#[allow(unsafe_code)]
mod simd;
#[cfg(test)]
mod testing;
#[doc(hidden)]
pub mod twins;

pub use decoder::{Decoder, split_xiph};
/// The complex FFT under the inverse MDCT, which AAC's SBR filter banks share (`pieria-aac`).
pub use fft::Fft;
/// The inverse MDCT Vorbis I defines, which AAC's decoder shares (`pieria-aac`).
pub use imdct::{Imdct, Work as ImdctWork};
pub use lengths::PacketLengths;
pub use pieria_core::audio::FloatBlock;
