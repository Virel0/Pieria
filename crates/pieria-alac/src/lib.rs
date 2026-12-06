//! Decoding ALAC (Apple Lossless) audio to PCM.
//!
//! Apple publishes only the layout of ALAC's setup data, the "magic cookie"
//! (`ALACMagicCookieDescription.txt`, beside its open-source codec), which [`Config`] reads.
//! Everything else, the frame layout, the entropy coder, prediction and channel mixing, was
//! learned from files that ffmpeg's and Apple's encoders make, run as black boxes, and confirmed
//! with crafted frames that ffmpeg's and Apple's decoders decode
//! (`docs/decisions/alac-and-wavpack-sources.md`). ALAC is lossless, so every observation was
//! checked sample for sample against the encoders' input; `docs/observations/alac-*.md` record
//! them, and `docs/decisions/alac-decoder.md` what is decoded and why.
//!
//! A [`Decoder`] takes frames, each independent of the others, and gives each as a planar `i32`
//! [`Block`] (`pieria_core`'s) at the stream's bit depth: 16, 20, 24 or 32 bits, 1 to 8
//! channels.

#![forbid(unsafe_code)]

mod bits;
mod config;
mod decoder;
mod predict;
mod rice;

pub use config::Config;
pub use decoder::{Block, Decoder};
