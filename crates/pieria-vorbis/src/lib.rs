//! Decoding Vorbis audio to PCM, written from Xiph's Vorbis I specification.
//!
//! A [`Decoder`] takes a stream's three header packets (identification, comment and setup), from
//! Ogg's first three packets or Matroska's `A_VORBIS` codec private data ([`split_xiph`],
//! [`Decoder::from_codec_private`]), then decodes its audio packets one at a time: every floor
//! type (0 and 1), residue type (0, 1 and 2), codebook lookup type (1 and 2), channel coupling
//! and block size switch the specification defines. Each packet gives a planar `f32`
//! [`FloatBlock`] (`pieria_core`'s), full scale at 1, in the channel order Vorbis I (4.3.9)
//! defines. [`Decoder::decode_batch`] decodes many packets at once on several threads, and
//! [`ogg::each_block`] decodes a whole Ogg file that way, trimmed by its granule positions.
//! `docs/decisions/vorbis-decoder.md` says what is decoded and why.

#![forbid(unsafe_code)]

mod bits;
mod codebook;
mod decoder;
mod fft;
mod floor;
mod floor0;
mod imdct;
pub mod ogg;
mod residue;
mod setup;
#[cfg(test)]
mod testing;

pub use decoder::{Decoder, split_xiph};
pub use pieria_core::audio::FloatBlock;
