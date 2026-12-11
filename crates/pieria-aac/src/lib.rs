//! Decoding AAC LC audio to PCM, learned without the standard that defines it: ISO/IEC 14496-3
//! is paid, so the layout of its frames was observed in what independent encoders write, and its
//! tables were measured with crafted frames decoded by two independent black-box decoders,
//! ffmpeg's and Apple's AudioToolbox, taken only where both agree
//! (`docs/decisions/mp3-and-aac-sources.md`).
//!
//! A [`Decoder`] takes a stream's setup (an AudioSpecificConfig, as MP4 and Matroska carry it,
//! or an ADTS header) and decodes its frames one at a time: long, start, short and stop
//! windows, both window shapes, M/S and intensity stereo, noise bands, temporal noise shaping,
//! pulses and coupling channels, for channel configurations 1 to 7, 11 and 12 (one to eight channels) and the
//! program configurations ffmpeg lays out by position ([`Program`]), in the setup or in a frame. Each
//! frame gives a planar `f32` [`FloatBlock`] of 1024 samples a channel, full scale at 1, in the
//! order the configuration lists its channels. HE-AAC's SBR, for one or two channels, is decoded at twice the
//! core's rate ([`sbr`]) when the setup signals it or, when the setup says nothing, the first
//! frame carries it, as ffmpeg decides; a mono core then gives two channels
//! (`docs/decisions/aac-he-signalling.md`), made by parametric stereo (HE-AACv2) where its SBR
//! data carries it ([`ps`], `docs/decisions/aac-ps-decode.md`), under a channel configuration
//! or a program configuration of one single channel or one pair. SBR with more channels is
//! refused as unsupported.
//!
//! - `docs/observations/aac-tables.md`: how each table was found ([`tables`]).
//! - `docs/observations/aac-syntax.md`: the frames' layout.
//! - `docs/observations/aac-decoding.md`: what each tool does to the audio.
//! - `docs/decisions/aac-decoder.md`: what is decoded, and where the two decoders differ.
//! - `docs/observations/aac-he-signalling.md`: how a stream says it's HE-AAC.
//! - `docs/observations/aac-ps-syntax.md`: parametric stereo's data, which [`ps`] reads.
//! - `docs/observations/aac-ps-decode.md`: parametric stereo in the decoder, frame by frame.
//! - `docs/observations/aac-program-config.md`: program configurations, and the speakers ffmpeg
//!   gives their channels.
//! - `docs/observations/aac-coupling.md`: coupling channel elements.
//!
//! The [`encoder`] writes AAC LC with the same tables and syntax, run backwards
//! (`docs/decisions/aac-encoder.md`).

#![deny(unsafe_code)]

mod bits;
mod decoder;
pub mod encoder;
mod huffman;
mod ics;
mod program;
pub mod ps;
pub mod sbr;
#[allow(unsafe_code)]
mod simd;
mod spectrum;
mod stereo;
mod synth;
pub mod tables;
#[cfg(test)]
mod testing;
mod tns;
#[doc(hidden)]
pub mod twins;

pub use decoder::{Decoder, Extensions, FRAME, extensions, extensions_in};
pub use pieria_core::audio::FloatBlock;
pub use program::{Program, Speaker};
