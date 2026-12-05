//! Decoding Opus audio to PCM, written from RFC 6716 (with the updates of RFC 8251).
//!
//! A [`Decoder`] decodes one Opus stream a packet at a time, from a Matroska block or an MP4
//! sample (or an Ogg packet), into 48 kHz planar `f32` samples, full scale at 1, as a
//! [`FloatBlock`] (`pieria_core`'s). [`packet`] reads a packet's table of contents and frames.
//! `docs/decisions/opus-decoder.md` says what is decoded and why.
//!
//! RFC 6716 makes its reference decoder's source code the normative specification; the tables
//! and the fixed-point arithmetic that output depends on follow it, under the notice in
//! `LICENSE-RFC6716`.

#![forbid(unsafe_code)]

mod celt;
mod decoder;
#[doc(hidden)]
pub mod fuzzing;
pub mod packet;
mod range;

pub use decoder::{Decoder, FloatBlock, SAMPLE_RATE};
