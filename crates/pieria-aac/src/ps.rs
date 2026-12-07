//! HE-AACv2's parametric stereo (PS), learned without the standard that defines it: its layout
//! and code books were measured with crafted frames decoded by ffmpeg's decoder
//! (`docs/decisions/mp3-and-aac-sources.md`).
//!
//! - [`Reader`]: the parametric stereo data in a mono core's SBR extended data, read frame by
//!   frame into each envelope's values (`docs/observations/aac-ps-syntax.md`).

mod syntax;

pub use syntax::{
    Envelope, Frame, Header, MAX_BANDS, MAX_CODED, MAX_ENVELOPES, MAX_PHASE_BANDS, Phases, Reader,
};
