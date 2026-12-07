//! HE-AAC's spectral band replication (SBR), learned without the standard that defines it:
//! every rule and table here was measured with crafted frames decoded by ffmpeg's and Apple's
//! AudioToolbox decoders (`docs/decisions/mp3-and-aac-sources.md`).
//!
//! - [`Bands`]: the frequency bands a header sets up (`docs/observations/aac-sbr-bands.md`).

mod bands;

pub use bands::{BandSettings, Bands, MAX_EDGES};
