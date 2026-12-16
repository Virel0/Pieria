//! Decoding WavPack audio to PCM.
//!
//! WavPack's author publishes the layout of its blocks: the 32-byte header, its flags, and the
//! framing and IDs of the metadata sub-blocks after it ("WavPack 4 & 5 Binary File / Block
//! Format"), which [`Header`] and the sub-block reader follow. What the sub-blocks hold, the
//! entropy coder, the decorrelation passes and the rebuilding of 32-bit integers and floats
//! were learned from the files ffmpeg's encoder makes, every detail checked sample for sample
//! against the encoder's input, and confirmed with crafted blocks that ffmpeg's decoder, the
//! only other one at hand, decodes (`docs/decisions/alac-and-wavpack-sources.md`).
//! `docs/observations/wavpack-*.md` record what was observed, and
//! `docs/decisions/wavpack-decoder.md` what is decoded and why.
//!
//! A [`Decoder`] takes blocks and gives each frame, one block for mono and stereo, a run of them
//! for more channels, as a planar [`Block`] of integers (8, 16, 24 or 32 bits) or a
//! [`FloatBlock`], with its WAV channel mask. [`each_frame`] reads WavPack files, and
//! [`each_frame_threaded`] does so decoding frames on several threads at once;
//! [`matroska_blocks`] splits a Matroska block into its WavPack blocks. Hybrid (lossy) blocks
//! decode to their lossy samples as WavPack's own decoder gives them, and with their correction
//! file's blocks ([`Decoder::block_corrected`], [`each_frame_corrected`],
//! [`each_frame_threaded_corrected`]), or the correction blocks a Matroska block carries
//! ([`MatroskaCorrections`]), to the lossless ones
//! (`docs/observations/wavpack-hybrid.md`, `docs/decisions/wavpack-hybrid.md`). DSD audio isn't
//! decoded.

#![forbid(unsafe_code)]

mod bits;
mod block;
mod correction;
mod decoder;
mod decorr;
mod file;
mod float;
mod header;
mod hybrid;
mod setup;
mod threaded;
mod words;

pub use decoder::{Block, Decoder, FloatBlock, Frame, MAX_BLOCK_SAMPLES, Samples};
pub use file::{MatroskaCorrections, each_frame, each_frame_corrected, matroska_blocks};
pub use header::{HEADER, Header};
pub use setup::{Layout, layout};
pub use threaded::{each_frame_threaded, each_frame_threaded_corrected};
