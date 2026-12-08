//! Decoding ALAC (Apple Lossless) audio to PCM, and encoding it.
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
//! channels; [`decode_threaded`] decodes a stream's frames on several threads at once. An
//! [`Encoder`] takes such blocks and makes frames of only the forms both decoders
//! observed read alike (`docs/decisions/alac-encoder.md`), with the [`Config`] a track carries.

#![forbid(unsafe_code)]

mod bits;
mod config;
mod decoder;
mod encoder;
mod predict;
mod rice;
mod threaded;

pub use config::Config;
pub use decoder::{Block, Decoder};
pub use encoder::{Encoder, FRAME_LENGTH, Frame, Settings};
pub use threaded::decode_threaded;
