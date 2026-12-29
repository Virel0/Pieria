//! Decoding Monkey's Audio to PCM.
//!
//! No full specification of the format is public, so this decoder is ported from the one its
//! author publishes under the 3-clause BSD licence (`docs/decisions/ported-decoders.md` says why
//! that is allowed here and nowhere else). The licence and its copyright notice are in this
//! crate's `LICENSE-MONKEYS-AUDIO`. `docs/decisions/monkeys-audio.md` records what is decoded.
//!
//! [`read`] opens a file and [`each_block`] decodes it, from its start or from any sample, on as
//! many threads as asked: frames, several seconds of audio each, don't depend on one another.
//! Every frame is checked against its checksum before any of it is handed on. Files of version
//! 3.93 and later decode, at every compression level: 8, 16, 24 and 32-bit integers and 32-bit
//! floats, of 1 to 32 channels.

#![forbid(unsafe_code)]

mod decoder;
mod file;
mod filter;
mod header;
mod number;
mod pcm;
mod predictor;
mod range;
mod stream;

pub use file::{File, read};
pub use header::{Info, Level};
pub use pcm::Samples;
pub use pieria_core::audio::{Block, FloatBlock};
pub use stream::each_block;
