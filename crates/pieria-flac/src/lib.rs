//! Decoding FLAC audio to PCM, written from RFC 9639, and checking it against the MD5 checksum a
//! stream carries, with MD5 written from RFC 1321.
//!
//! A [`FrameDecoder`] decodes FLAC frames one at a time, as a container gives them (one per
//! Matroska block or MP4 sample, with the STREAMINFO from the track's setup data, which
//! `pieria_headers::flac` reads), handing back each [`Block`] of audio; [`Block::update_md5`]
//! feeds an [`Md5`] the way STREAMINFO's checksum covers the audio.
//!
//! Every decoded sample is an `i32` at the stream's bit depth, 4 to 32 bits, each channel's
//! samples together (planar); [`Block::interleave`] and [`Block::channel_f32`] give the other
//! shapes jobs ask for. `docs/decisions/pcm-output.md` says why.

#![forbid(unsafe_code)]

mod bits;
mod crc;
mod frame;
mod header;
mod md5;
mod predict;
mod stereo;
mod subframe;
#[cfg(test)]
mod testing;

pub use frame::{Block, FrameDecoder};
pub use md5::Md5;
