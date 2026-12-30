//! Decoding MPEG audio to PCM: MP3 (MPEG-1, MPEG-2 and MPEG-2.5 Layer III), and MP2 and MP1
//! (layers II and I at MPEG-1's and MPEG-2's rates); and encoding MP3 ([`encoder`]).
//!
//! Only paid ISO standards define MP3, so this decoder is written from observation
//! (`docs/decisions/mp3-and-aac-sources.md`): the layout of each syntax element from LAME's
//! files, confirmed with crafted frames, and every table and constant measured from two
//! independent black-box decoders, ffmpeg's and Apple's AudioToolbox, by the scripts in
//! `src/tables/`. `docs/observations/mp3-*.md` record what was observed and measured, and
//! `docs/decisions/mp3-decoder.md` what is decoded and why.
//!
//! A [`Decoder`] takes frames in order, keeping the bit reservoir and the overlap between
//! them, and gives each frame's samples as a planar `f32` [`FloatBlock`] (`pieria_core`'s),
//! full scale at 1: mono, or left then right. Every sample rate, mono, stereo, dual channel
//! and joint stereo (mid/side and intensity), and long, short and mixed blocks decode, except
//! mixed blocks at 8 kHz and intensity stereo in mixed blocks, where the two decoders measured
//! disagree or weren't measured. Layers I and II (`layers.rs`) share the filter bank, with
//! their tables measured by `tables/measure_layers.py` (`docs/observations/mp2-layout.md`).

#![forbid(unsafe_code)]

mod bits;
mod decoder;
pub mod encoder;
mod header;
mod huffman;
mod hybrid;
mod info;
mod lanes;
mod layers;
mod polyphase;
mod scalefactors;
mod side;
mod spectrum;
mod stereo;
mod tables;
#[doc(hidden)]
pub mod twins;

pub use decoder::Decoder;
pub use encoder::Encoder;
pub use header::{Header, Version};
pub use info::{DECODER_DELAY, Info};
pub use pieria_core::audio::FloatBlock;
pub use polyphase::Polyphase;
