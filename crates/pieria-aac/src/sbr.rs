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

mod adjust;
mod bands;
mod patches;
pub mod qmf;

pub use adjust::{AdjustSettings, Adjuster, Envelope, Limiter, envelope_energy, noise_ratio};
pub use bands::{BandSettings, Bands, MAX_EDGES};
pub use patches::{Patch, Patches};
