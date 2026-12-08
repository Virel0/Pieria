//! Decoding AC-3 and E-AC-3 audio to PCM, and encoding PCM to them, written from ETSI TS 102 366
//! v1.4.1 and its annex E.
//!
//! A [`Decoder`] decodes one sync frame at a time, from a raw stream, a Matroska block or an
//! MP4 sample, keeping the overlap between frames; for E-AC-3, a frame is independent
//! substream 0 with the dependent substreams that add channels to it. Each [`Frame`] holds 256
//! samples per channel for each of its blocks (1536 for AC-3) as a planar `f32` [`FloatBlock`]
//! (`pieria_core`'s), full scale at 1, in the order its locations give: for AC-3, the stream's
//! own, which its [`Layout`] gives. [`Options`] choose how much dynamic range control to apply
//! and whether zero-bit mantissas get dither. [`decode_threaded`] decodes frames ahead on
//! several threads, giving through [`Threaded::decode`] what a `Decoder` gives, call for call;
//! [`frame_len`] splits a raw stream into what each call takes, for its reading thread.
//! `docs/decisions/ac3-decoder.md` says what is decoded and why.
//!
//! An [`Encoder`] does the reverse: planar `f32` blocks in, in the same channel order, AC-3 or
//! E-AC-3 frames out, as its [`Settings`] say (`docs/decisions/ac3-encoder.md`).

#![deny(unsafe_code)]

mod allocation;
mod bits;
mod bsi;
mod crc;
mod decoder;
mod eac3;
mod encoder;
mod exponents;
mod fft;
mod imdct;
mod layout;
mod mantissa;
mod side;
#[allow(unsafe_code)]
mod simd;
mod state;
mod tables;
mod threaded;
#[doc(hidden)]
pub mod twins;

pub use decoder::{Decoder, FRAME_SAMPLES, FloatBlock, Frame, Options, frame_len};
pub use encoder::{AC3_BIT_RATES, Encoder, Kind, MIN_BIT_RATE, PRIMING, Settings};
pub use layout::Layout;
pub use threaded::{Threaded, decode_threaded};
