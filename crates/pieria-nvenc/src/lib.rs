//! H.264 encoding on NVIDIA GPUs through NVENC, NVIDIA's own encoding interface, beside the
//! Vulkan Video encoder in `pieria-gpu`, so the two can be compared on the same GPU
//! (`docs/decisions/nvenc.md`).
//!
//! [`Nvidia::open`] loads NVIDIA's driver libraries at run time (`libcuda.so.1` and
//! `libnvidia-encode.so.1`), so Pieria runs on machines without them and says so
//! ([`Error::unavailable`]), and opens an NVENC session for the [`Settings`] asked for: High
//! profile, segments of [`Settings::gop`] pictures that each start with an IDR picture, no B
//! pictures, and the stream's parameter sets kept out of the pictures for Pieria to place.
//!
//! The calls into NVIDIA's libraries are in one module, `sys`, each `unsafe` block saying what
//! makes it sound; the structures they take are translated by hand from NVIDIA's header in
//! `ffi`, their layout checked at build time. What the driver gives back is checked as a file
//! would be.

#![deny(unsafe_code)]

mod error;
#[allow(
    dead_code,
    reason = "the structures mirror C's: fields are there for their layout"
)]
mod ffi;
mod settings;
#[allow(unsafe_code)]
mod sys;

pub use error::Error;
pub use settings::{RateControl, Settings, Tuning};
pub use sys::Nvidia;
