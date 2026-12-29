//! Decoding MPEG-4 Part 2 video, which DivX and Xvid write, to frames. The standard, ISO/IEC 14496-2,
//! isn't free, so the format was learned from files and crafted pictures given to other decoders
//! (`docs/observations/mpeg4-part2.md`), and from ITU-T H.263, whose codes and prediction it shares
//! (`docs/decisions/mpeg4-part2-decoder.md`).
//!
//! A [`Decoder`] takes a video stream and gives out frames in display order ([`Picture`]).
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits).

#![deny(unsafe_code)]

mod block;
mod decoder;
mod frame;
mod headers;
mod output;
mod parse;
mod pictures;
mod predict;
mod rebuild;
#[cfg(test)]
mod synth;
mod tables;
#[cfg(test)]
mod tests;
mod threaded;
mod warp;

pub use decoder::Decoder;
pub use headers::{Colour, PictureType, Sequence};
pub use output::{Picture, Stats};
pub use threaded::decode_threaded;
