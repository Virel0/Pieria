//! Decoding VC-1 video (SMPTE ST 421:2013) to pictures, written from the standard alone
//! (`docs/decisions/vc1-cpu-decoder.md`).

#![forbid(unsafe_code)]

mod advanced;
mod b_mb;
mod bits;
mod block;
mod deblock;
mod deblock_frame;
mod decoder;
mod drive;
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
mod state;
mod tables;
mod threaded;
mod transform;
mod vlc;

pub use decoder::{Decoder, Sink};
pub use output::{Picture, Stats, Stream};
pub use pieria_headers::vc1::{FrameCoding, PictureType, Profile};
pub use threaded::{decode_threaded, default_threads};

#[cfg(test)]
mod synth;
#[cfg(test)]
mod tests;
