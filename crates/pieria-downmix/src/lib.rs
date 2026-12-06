//! Folding decoded audio's channels down to mono, stereo or 5.1, with the levels ffmpeg's
//! channel conversion uses by default (`-ac N`) or ones a host sets, as Melete's
//! `aresample=ochl=stereo:clev=…:slev=…:lfe_mix_level=…:rematrix_maxval=1` does.
//!
//! A [`Downmix`] is a matrix: each output channel a weighted sum of the input channels, the
//! weights chosen from the inputs' speakers as `docs/observations/downmix.md` records them from
//! ffmpeg's output, and scaled down together, where asked, so that no output can pass full
//! scale. Floats are mixed in floats; integers of up to 16 bits in 15-bit fixed point, as
//! ffmpeg's 16-bit path does, wider ones in floats and rounded back.
//! `docs/decisions/downmix.md` says why.

#![forbid(unsafe_code)]

mod matrix;
mod mix;

pub use matrix::{Layout, Levels};
pub use mix::Downmix;
