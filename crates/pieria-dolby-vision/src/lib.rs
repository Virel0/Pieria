//! Dolby Vision profile 5 as HDR10, on the processor: the reference the GPU's pass is checked
//! against. Profile 5 is a single 10-bit layer coded in IPT-PQ-c2 and reshaped; each picture's
//! RPU says how to undo the reshaping and how its colours relate to RGB. This crate
//!
//! - rebuilds the 12-bit IPT-PQ-c2 picture with the composer of ETSI GS CCM 001 V1.1.1, clause
//!   5.4 ([`Composer`]): polynomial and regression (MMR) mappings between pivots, the luma
//!   downsampling filter regression reads, and the rounding and clipping of 5.4.3.3, with the
//!   residual off as a single-layer stream has it;
//! - turns IPT-PQ-c2 into BT.2020 ([`Conversion`]): the RPU's `YCCtoRGB` matrix and offsets to
//!   L'M'S', SMPTE ST 2084's EOTF to linear light, the RPU's `RGBtoLMS` matrix to LMS without
//!   cross-talk, BT.2020's LMS matrix undone to linear BT.2020 RGB, and back through ST 2084 to
//!   PQ R'G'B' and BT.2020 Y'CbCr;
//! - gives HDR10's mastering display luminance from `source_min_PQ` and `source_max_PQ`
//!   ([`Mastering`]);
//! - does both to whole 4:2:0 pictures ([`compose`], [`to_hdr10`]), with the RPUs of a stream
//!   followed in order ([`Rpus`]);
//! - rebuilds decoded pictures at a speed a server without a GPU can use, in 32-bit floats
//!   ([`Quick`]).
//!
//! The RPU syntax is `pieria_headers::dolby_vision::rpu`'s. What the published texts leave open
//! is recorded in `docs/observations/dolby-vision-profile-5.md`.
//!
//! **Off by default.** Everything here is compiled only with the `dolby-vision-5` feature;
//! without it the crate is empty. The methods come from Dolby's patents, so builds for the App
//! Store and default builds leave it out (`docs/decisions/dolby-vision-profile-5.md`).

#![forbid(unsafe_code)]

#[cfg(feature = "dolby-vision-5")]
mod composer;
#[cfg(feature = "dolby-vision-5")]
mod convert;
#[cfg(feature = "dolby-vision-5")]
mod picture;
#[cfg(feature = "dolby-vision-5")]
mod quick;
#[cfg(feature = "dolby-vision-5")]
mod rpus;
#[cfg(all(test, feature = "dolby-vision-5"))]
mod testing;

#[cfg(feature = "dolby-vision-5")]
pub use composer::{ChromaPiece, Composer, Regression};
#[cfg(feature = "dolby-vision-5")]
pub use convert::{Conversion, ConversionParts, Mastering, Matrix3, pq_eotf, pq_inverse};
#[cfg(feature = "dolby-vision-5")]
pub use picture::{Picture, compose, luma_at_chroma, to_hdr10};
#[cfg(feature = "dolby-vision-5")]
pub use quick::Quick;
#[cfg(feature = "dolby-vision-5")]
pub use rpus::{Rpus, Step};
