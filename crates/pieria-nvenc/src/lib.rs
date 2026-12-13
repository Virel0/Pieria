//! H.264 encoding on NVIDIA GPUs through NVENC, NVIDIA's own encoding interface, beside the
//! Vulkan Video encoder in `pieria-gpu`, so the two can be compared on the same GPU
//! (`docs/decisions/nvenc.md`); and AV1 decoding through NVDEC, NVIDIA's own decoding interface,
//! with `pieria-gpu`'s AV1 front end ([`nvdec::Av1Decoder`], `docs/decisions/nvdec.md`).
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
pub mod nvdec;
mod settings;
#[allow(unsafe_code)]
mod sys;

use pieria_core::Limits;

pub use encoder::{Encoder, Hardware, Packet, Submitted, nv12_from_yuv420p};
pub use error::Error;
pub use settings::{RateControl, Settings, Tuning};
pub use sys::Nvidia;

/// Encodes pictures on NVIDIA's NVENC: an [`Encoder`] driving an [`Nvidia`] session.
pub struct NvidiaEncoder(Encoder<sys::Session>);

impl NvidiaEncoder {
    /// The stream's sequence and picture parameter sets, as Annex B.
    pub fn parameter_sets(&self) -> &[u8] {
        self.0.parameter_sets()
    }

    /// As [`Encoder::push`].
    pub fn push(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.push(picture, out)
    }

    /// As [`Encoder::push_idr`].
    pub fn push_idr(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.push_idr(picture, out)
    }

    /// As [`Encoder::flush`].
    pub fn flush(&mut self, out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.flush(out)
    }

    /// As [`Encoder::finish`].
    pub fn finish(&mut self, out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.finish(out)
    }
}

/// Opens an NVENC session for `settings` on the CUDA device numbered `device` from 0, ready to
/// take pictures. Dropping the encoder before [`NvidiaEncoder::finish`] ends the stream and
/// waits for the driver before freeing anything.
///
/// The session is driven only through the encoder returned: NVIDIA's driver crashes when a
/// picture is read too early, so [`Nvidia`] offers no [`Hardware`] calls of its own.
///
/// ```compile_fail
/// use pieria_nvenc::{Hardware, Nvidia};
///
/// fn read_too_early(nvidia: &mut Nvidia) {
///     let _ = nvidia.take(0, &mut Vec::new(), 1024);
/// }
/// ```
pub fn open(settings: Settings, device: u32, limits: &Limits) -> Result<NvidiaEncoder, Error> {
    let nvidia = Nvidia::open_on(device, &settings, limits)?;
    Encoder::new(sys::Session(nvidia), settings, limits).map(NvidiaEncoder)
}
