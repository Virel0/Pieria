//! Decoding VC-1 video (SMPTE ST 421:2013) to pictures, written from the standard alone
//! (`docs/decisions/vc1-cpu-decoder.md`).
//!
//! A [`Decoder`] takes a stream a unit at a time and gives out pictures in display order
//! ([`Picture`]): the Simple, Main and Advanced profiles' progressive pictures and the Advanced
//! profile's interlaced frame and field pictures; I, P, B, BI and skipped pictures; every
//! motion vector mode and transform size; intensity compensation, overlap smoothing, the loop
//! filter, slices, range reduction and range mapping. Pictures coded at a smaller size
//! (`RESPIC`) are refused as unsupported. Damage doesn't stop it: what a damaged slice hides is
//! concealed and counted.
//!
//! [`decode_threaded`] runs a decoder whose B pictures decode on worker threads.
//!
//! Everything a stream can make large is bounded by [`Limits`](pieria_core::Limits): a
//! frame's planes and a picture's units are each within one allocation.

#![deny(unsafe_code)]

mod advanced;
mod b_mb;
mod bits;
mod block;
mod deblock;
mod deblock_frame;
mod decoder;
mod drive;
mod field;
mod field_b;
mod field_mc;
mod field_mv;
mod frame;
mod frame_b;
mod frame_mb;
mod frame_mc;
mod frame_mv;
mod inter;
mod intra;
mod intra_mb;
mod mc;
mod mv;
mod order;
mod output;
mod overlap;
mod p_mb;
mod pic;
mod predict;
mod range;
#[allow(unsafe_code)]
mod simd;
mod state;
mod tables;
mod threaded;
mod transform;
#[cfg(any(test, feature = "twins"))]
#[doc(hidden)]
pub mod twins;
mod vlc;

pub use decoder::{Decoder, Sink};
pub use output::{Picture, Stats, Stream};
pub use pieria_headers::vc1::{FrameCoding, PictureType, Profile};
pub use threaded::{decode_threaded, default_threads};

#[cfg(test)]
mod synth;
#[cfg(test)]
mod tests;
