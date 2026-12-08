//! HE-AAC's spectral band replication (SBR), learned without the standard that defines it:
//! every rule and table here was measured with crafted frames decoded by ffmpeg's and Apple's
//! AudioToolbox decoders (`docs/decisions/mp3-and-aac-sources.md`).
//!
//! - [`Bands`]: the frequency bands a header sets up (`docs/observations/aac-sbr-bands.md`).
//! - [`Patches`]: the copies of the core's subbands that fill SBR's range
//!   (`docs/observations/aac-sbr-patches.md`).
//! - [`qmf`]: the analysis and synthesis filter banks (`docs/observations/aac-sbr-qmf.md`).
//! - [`Adjuster`]: the gains that scale the copies to the envelopes
//!   (`docs/observations/aac-sbr-adjust.md`).
//! - Inverse filtering: the copies whitened as each frame's modes ask
//!   (`docs/observations/aac-sbr-invf.md`).
//! - [`read`]: the SBR data of a fill element (`docs/observations/aac-sbr.md`,
//!   `docs/observations/aac-sbr-syntax.md`).
//! - [`Element`]: the decoder joining them, frame by frame, for one channel or a pair
//!   (`docs/observations/aac-sbr-decode.md`).

pub(crate) mod adjust;
mod bands;
mod decode;
mod grid;
mod levels;
mod patches;
pub mod qmf;
mod syntax;
pub(crate) mod whiten;

pub use adjust::{AdjustSettings, Adjuster, Envelope, Limiter, envelope_energy, noise_ratio};
pub use bands::{BandSettings, Bands, MAX_EDGES};
#[cfg(test)]
pub(crate) use decode::tests::subbands;
pub use decode::{Element, OUTPUT};
pub use grid::Borders;
pub use patches::{Patch, Patches};
#[cfg(test)]
pub(crate) use syntax::parametric_stereo;
pub use syntax::{
    Channel, EXTENSIONS, Grid, Header, MAX_BANDS, MAX_ENVELOPES, MAX_FILL, Payload, Setup, read,
};
pub(crate) use syntax::{PARAMETRIC_STEREO, extension};
