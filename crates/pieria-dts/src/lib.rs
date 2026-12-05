//! Decoding DTS Coherent Acoustics audio to PCM, written from ETSI TS 102 114 v1.6.1.
//!
//! A [`Decoder`] decodes one core frame at a time, from a raw stream, a Matroska block or an
//! MP4 sample, keeping the filter banks' history between frames. Each [`Frame`] holds 32
//! samples per channel for each of the frame's blocks as a planar `f32` [`FloatBlock`]
//! (`pieria_core`'s), full scale at 1, in the order its [`Layout`] gives. The extensions a core
//! frame may carry (XCH, X96, XXCH) and a DTS-HD extension substream after it are stepped
//! over: the core is a whole 5.1 mix of its own. `docs/decisions/dts-decoder.md` says what is
//! decoded and why.

#![forbid(unsafe_code)]

mod bits;
mod decoder;
mod filter;
mod header;
mod huffman;
mod layout;
mod lfe;
mod subframe;
mod tables;

pub use decoder::{Decoder, FloatBlock, Frame, Options};
pub use layout::Layout;
