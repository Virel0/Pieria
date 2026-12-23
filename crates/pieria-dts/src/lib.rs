//! Decoding DTS Coherent Acoustics audio to PCM, written from ETSI TS 102 114 v1.6.1.
//!
//! A [`Decoder`] decodes one core frame at a time, from a raw stream, a Matroska block or an
//! MP4 sample, keeping the filter banks' history between frames. Each [`Frame`] holds 32
//! samples per channel for each of the frame's blocks as a planar `f32` [`FloatBlock`]
//! (`pieria_core`'s), full scale at 1, the core's channels in the order its [`Layout`] gives.
//! The extensions of the core (ETSI TS 102 114, clause 6) are decoded with it, in the core frame
//! or a DTS-HD extension substream after it: XCH's and XXCH's channels follow the core's, X96
//! doubles the rate, 64 samples a block, and XBR adds resolution to the core's channels and
//! theirs. The rest of a substream is stepped over and the frame marked incomplete. `docs/decisions/dts-decoder.md` and
//! `docs/decisions/dts-extensions.md` say what is decoded and why. A [`FixedDecoder`] decodes the core again in the fixed-point arithmetic a
//! DTS-HD lossless stream's channels over it were coded against, with its XCH, XXCH and XBR
//! extensions, for [`Lossless`].
//! An [`LbrDecoder`] decodes DTS-HD low bit rate coding (LBR, DTS Express) to its embedded stereo
//! downmix, as measured against ffmpeg's decoder, marking complete only the frames taken as
//! within an audibility bound of it; [`Decoder`] decodes a frame of LBR alone through it
//! (`docs/decisions/dts-lbr.md`).

#![deny(unsafe_code)]

mod bits;
mod decoder;
mod extension;
mod filter;
mod filter64;
mod fixed;
mod header;
mod huffman;
mod layout;
mod lbr;
mod lfe;
mod sample;
#[allow(unsafe_code)]
mod simd;
mod subframe;
mod tables;
#[doc(hidden)]
pub mod twins;
mod x96;
mod xbr;
mod xll;

pub use decoder::{Decoder, FloatBlock, Frame, Options};
pub use fixed::{FixedDecoder, FixedFrame};
pub use layout::Layout;
pub use lbr::{LbrDecoder, LbrFrame};
pub use xll::{
    BufferedXll, Core, Lossless, LosslessBuffer, LosslessData, LosslessFrame, lossless_data,
};
