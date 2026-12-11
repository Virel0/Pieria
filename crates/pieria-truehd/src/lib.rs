//! Decoding Dolby TrueHD (MLP) audio to PCM, losslessly.
//!
//! No free specification describes TrueHD's coding. What this crate reads comes from three
//! kinds of source, as `docs/decisions/truehd.md` sets out: Dolby's published high-level
//! bitstream description (2018) for the access units, syncs, substream directory, restart
//! headers and every check the stream carries; the Meridian Lossless Packing patents
//! (US 6,611,212 and US 6,664,913) for what the matrices, the dither and the lossless check do;
//! and observation, recorded in `docs/observations/truehd-decoding.md`, for the rest: the block
//! headers, the Huffman codebooks, the prediction filters' rounding, and the noise. Observation
//! meant running ffmpeg's decoder as a black box on crafted streams, and checking decoded
//! streams sample for sample against it; no decoder's code was read.
//!
//! A [`Decoder`] takes access units one at a time, from a raw stream, a Matroska block or an
//! MP4 sample, and gives each as a [`Frame`]: a planar 24-bit block of the largest
//! presentation the stream carries of up to eight channels: its 8-channel presentation (the
//! 7.1 or 5.1 bed of a stream with Dolby Atmos), else its 6-channel one, else its 2-channel
//! one. The substream that carries Atmos's objects is not decoded, as players that take PCM
//! don't decode it either. Every check the stream carries is made: the check nibbles, the
//! major sync's and restart headers' CRCs, each substream's parity and CRC, and the lossless
//! check of the decoded samples; one that fails is an error.

#![forbid(unsafe_code)]

mod bits;
mod block;
mod check;
#[cfg(test)]
mod craft;
mod decoder;
mod huffman;
mod layout;
mod matrix;
mod noise;
mod params;
mod restart;
mod sync;

pub use decoder::{Decoder, Frame};
pub use layout::Speaker;
