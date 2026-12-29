//! Decoding FLAC audio to PCM and encoding it, written from RFC 9639, and checking it against the
//! MD5 checksum a stream carries, with MD5 written from RFC 1321.
//!
//! [`read`] reads a FLAC file's marker and metadata blocks, and [`each_block`] decodes its frames
//! in order, handing each [`Block`] of audio (`pieria_core`'s) to the caller and checking the
//! whole against STREAMINFO's MD5 if asked; [`each_block_threaded`] does the same with frames
//! decoded on several threads at once. Frames from a container, one per Matroska block or
//! MP4 sample, go through a [`FrameDecoder`] instead, given the STREAMINFO from the track's setup
//! data (`pieria_headers::flac`); [`BlockMd5::update_md5`] feeds an [`Md5`] the way STREAMINFO's
//! checksum covers the audio.
//!
//! Every decoded sample is an `i32` at the stream's bit depth, 4 to 32 bits, each channel's
//! samples together (planar); [`Block::interleave`] and [`Block::channel_f32`] give the other
//! shapes jobs ask for. `docs/decisions/pcm-output.md` says why.
//!
//! [`each_ogg_block`] decodes FLAC carried in Ogg the same way, a frame per packet.
//!
//! An [`Encoder`] takes such blocks and hands out FLAC frames, for a native file whose start
//! [`file_header`] writes, or for a container track whose setup [`codec_private`] gives.

#![deny(unsafe_code)]

mod bits;
mod crc;
mod encoder;
mod file;
mod frame;
mod header;
mod last;
mod md5;
mod ogg;
mod parallel;
mod predict;
#[allow(unsafe_code)]
mod simd;
mod stereo;
mod subframe;
#[cfg(test)]
mod testing;
#[doc(hidden)]
pub mod twins;
mod window;

pub use encoder::{
    Encoder, Frame, STREAMINFO_AT, Settings, codec_private, file_header, stream_info_block,
};
pub use file::{Decoded, FlacFile, Md5Check, Metadata, each_block, read};
pub use frame::{Block, FrameDecoder};
pub use last::{LastFrame, last_frame};
pub use md5::{BlockMd5, Md5};
pub use ogg::each_ogg_block;
pub use parallel::each_block_threaded;
