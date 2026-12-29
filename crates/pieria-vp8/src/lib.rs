//! Decoding VP8 video on the processor, written from RFC 6386, the format's published
//! specification (`docs/decisions/vp8-decoder.md`).
//!
//! A [`Decoder`] takes a VP8 stream a chunk at a time, as a container holds its samples, and hands
//! on the frames it shows ([`Frame`]) as NV12, each with the tag of the chunk that showed it, as
//! `pieria-vp9` does. VP8 is always 4:2:0 at 8 bits.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): each frame's
//! planes are allocations within them.

#![deny(unsafe_code)]

mod boolean;
#[cfg(test)]
mod craft;
mod decoder;
mod error;
mod frame;
mod header;
mod inter;
mod intra;
mod job;
mod loopfilter;
mod modes;
mod mvs;
mod output;
mod recon;
#[allow(unsafe_code)]
mod simd;
mod tables;
mod threaded;
mod tokens;
mod transform;
#[cfg(any(test, feature = "twins"))]
#[doc(hidden)]
pub mod twins;

pub use decoder::{Decoder, Sink};
pub use error::DecodeError;
pub use output::{Frame, Stats};
pub use threaded::{decode_threaded, default_threads};
