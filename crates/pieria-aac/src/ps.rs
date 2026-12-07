//! HE-AACv2's parametric stereo (PS), learned without the standard that defines it: its layout
//! and code books were measured with crafted frames decoded by ffmpeg's decoder
//! (`docs/decisions/mp3-and-aac-sources.md`).
//!
//! - [`Reader`]: the parametric stereo data in a mono core's SBR extended data, read frame by
//!   frame into each envelope's values (`docs/observations/aac-ps-syntax.md`).
//! - [`hybrid`]: the hybrid bands the lowest QMF subbands split into, and the parameter band
//!   each band follows (`docs/observations/aac-ps-hybrid.md`).
//! - [`decorrelate`]: the decorrelated signal made from the mono one, per hybrid band and
//!   subband, with its transient gain (`docs/observations/aac-ps-decorrelate.md`).
//! - [`mix`]: the two channels mixed from the mono and decorrelated signals, envelope by
//!   envelope (`docs/observations/aac-ps-mix.md`).
//! - [`channels`]: the decoder's two channels, frame by frame, from the data each frame's SBR
//!   data carries or lacks (`docs/observations/aac-ps-decode.md`).

pub mod channels;
pub mod decorrelate;
pub mod hybrid;
pub mod mix;
mod syntax;

pub use syntax::{
    Envelope, Frame, Header, MAX_BANDS, MAX_CODED, MAX_ENVELOPES, MAX_PHASE_BANDS, Phases, Reader,
    Refusal,
};
