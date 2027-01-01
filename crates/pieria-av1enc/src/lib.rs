//! Encoding AV1 video on the CPU, written from the AV1 Bitstream & Decoding Process
//! Specification (v1.0.0 with errata 1) alone (`docs/decisions/av1-encoder.md`).
//!
//! An [`Encoder`] codes each [`Picture`] (4:2:0, 8 or 10 bits) at a fixed quantizer as a shown
//! key frame, or as an inter frame predicting from the reconstruction of the frame before, into
//! a temporal unit of OBUs, and if asked gives back the reconstruction a decoder makes of it; a [`Gop`]
//! puts a key frame every so many frames and inter frames between, at the settings' quantizer
//! or at quantizers sized to a target bit rate ([`Rate`]). Square partitions from
//! 32 × 32 down to 8 × 8, and 64 × 64 inter blocks without residual; every intra prediction mode
//! but chroma from luma, palette and filter intra, without angle deltas; inter blocks from the
//! frame before with the motion vector stack's candidates or a searched vector at quarter
//! samples; DCT and ADST transforms. The deblocking loop filter, CDEF and loop restoration
//! can each be switched on with [`Tools`].
//! [`ivf_header`] and [`ivf_frame_header`] wrap the units in IVF.

#![deny(unsafe_code)]

mod bits;
mod cdef;
mod cdf;
mod coarse;
mod coeffs;
mod crew;
mod deblock;
mod ec;
mod encoder;
mod forward;
mod frame;
mod gop;
mod inter;
mod ivf;
mod lean;
mod motion;
mod mvcode;
mod mvstack;
mod obu;
mod order;
mod parallel;
mod plane;
mod planes_in;
mod predict;
mod preset;
mod quant;
mod rate;
mod restore;
mod search;
mod signal;
#[allow(unsafe_code)]
mod simd;
mod tables;
mod tiles;
mod tools;
mod transform;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;
mod write;

pub use encoder::{Encoded, Encoder, Picture, Settings, default_threads};
pub use gop::Gop;
pub use ivf::{ivf_frame_header, ivf_header};
pub use pieria_videnc::picture::Shared;
pub use planes_in::Planes;
pub use preset::Preset;
pub use rate::Rate;
pub use signal::Signal;
pub use tiles::{Spacing, Tiling};
pub use tools::Tools;
