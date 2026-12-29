//! Decoding Musepack to PCM.
//!
//! No specification of the format is public, so this decoder is ported from `libmpcdec`, which
//! its makers publish under the 3-clause BSD licence (`docs/decisions/ported-decoders.md` says why
//! that is allowed here and nowhere else). The licence and its copyright notice are in this
//! crate's `LICENSE-MUSEPACK`. `docs/decisions/musepack.md` records what is decoded.
//!
//! [`read`] opens a file and [`each_block`] decodes it, from its start or from any sample. Files
//! of stream versions 7 and 8 decode, to 32-bit floats of one or two channels, the encoder's
//! delay and what the last frame has past the sound's end left out. The replay gain a file
//! states is given ([`Gain`]) and not applied.
//!
//! A frame is 36 slots of 32 subbands, each band's samples quantized in one of 18 ways and scaled
//! by three factors. The filter bank that turns them into sound is MPEG audio's, `pieria-mp3`'s.

#![forbid(unsafe_code)]

mod bits;
mod file;
mod frame;
mod header;
mod sound;
mod stream;
mod sv7;
mod sv8;
mod tables;

pub use file::{File, read};
pub use header::{Gain, Info};
pub use pieria_core::audio::FloatBlock;
pub use stream::{each_block, end};
