//! H.264 encoding on NVIDIA GPUs through NVENC, NVIDIA's own encoding interface, beside the
//! Vulkan Video encoder in `pieria-gpu`, so the two can be compared on the same GPU
//! (`docs/decisions/nvenc.md`).
//!
//! [`open`] loads NVIDIA's driver libraries at run time (`libcuda.so.1` and
//! `libnvidia-encode.so.1`), so Pieria runs on machines without them and says so
//! ([`Error::unavailable`]). Pictures are raw NV12 in host memory; each is copied into CUDA
//! memory and encoded there. The stream is cut into segments of [`Settings::gop`] pictures, each
//! an IDR picture then P pictures only, with no B pictures and nothing referring across a
//! segment's start, and each IDR picture comes after the stream's parameter sets, so every
//! segment decodes on its own as Annex B.
//!
//! The calls into NVIDIA's libraries are in one module, `sys`, each `unsafe` block saying what
//! makes it sound; the structures they take are translated by hand from NVIDIA's header in
//! `ffi`, their layout checked at build time. The encoding loop ([`Encoder`]) works through the
//! safe [`Hardware`] trait, which tests and fuzzing answer with made-up drivers, and it checks
//! what the driver gives back as it would a file.

#![deny(unsafe_code)]

mod annex_b;
mod encoder;
mod error;
#[allow(
    dead_code,
    reason = "the structures mirror C's: fields are there for their layout"
)]
mod ffi;
mod settings;
#[allow(unsafe_code)]
mod sys;

use pieria_core::Limits;

pub use encoder::{Encoder, Hardware, Packet, Submitted, nv12_from_yuv420p};
pub use error::Error;
pub use settings::{RateControl, Settings, Tuning};
pub use sys::Nvidia;

/// Opens an NVENC session for `settings` on the CUDA device numbered `device` from 0, ready to
/// take pictures.
pub fn open(settings: Settings, device: u32, limits: &Limits) -> Result<Encoder<Nvidia>, Error> {
    let nvidia = Nvidia::open_on(device, &settings, limits)?;
    Encoder::new(nvidia, settings, limits)
}
