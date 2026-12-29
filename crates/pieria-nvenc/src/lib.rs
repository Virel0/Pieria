//! H.264, H.265 and AV1 encoding on NVIDIA GPUs through NVENC, NVIDIA's own encoding interface,
//! beside the Vulkan Video encoders in `pieria-gpu`, so the two can be compared on the same GPU
//! (`docs/decisions/nvenc.md`, `docs/decisions/nvenc-hevc-av1.md`); and AV1 decoding through
//! NVDEC, NVIDIA's own decoding interface, with `pieria-gpu`'s AV1 front end
//! ([`nvdec::Av1Decoder`], `docs/decisions/nvdec.md`).
//!
//! [`open`] and [`open_codec`] load NVIDIA's driver libraries at run time (`libcuda.so.1` and
//! `libnvidia-encode.so.1`), so Pieria runs on machines without them and says so
//! ([`Error::unavailable`]). Pictures are raw NV12, or P010 for 10-bit [`Codec`]s, in host
//! memory; each is copied into CUDA memory and encoded there. The stream is cut into segments
//! of [`Settings::gop`] pictures, each an IDR picture (an AV1 key frame) then P pictures only,
//! with no B pictures and nothing referring across a segment's start. In H.264 and H.265 each
//! IDR picture comes after the stream's parameter sets, so every segment decodes on its own as
//! Annex B; in AV1 each picture is a temporal unit of OBUs in the low overhead bitstream format,
//! and each key frame comes after the sequence header.
//!
//! The calls into NVIDIA's libraries are in one module, `sys`, each `unsafe` block saying what
//! makes it sound; the structures they take are translated by hand from NVIDIA's header in
//! `ffi`, their layout checked at build time. The encoding loop ([`Encoder`]) works through the
//! safe [`Hardware`] trait, which tests and fuzzing answer with made-up drivers, and it checks
//! what the driver gives back as it would a file.

#![deny(unsafe_code)]

mod annex_b;
mod av1;
mod codec;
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

pub use codec::Codec;
pub use encoder::{Encoder, Hardware, Packet, Submitted, nv12_from_yuv420p};
pub use error::Error;
pub use settings::{RateControl, Settings, Tuning};
pub use sys::{GpuPicture, Nvidia};

/// Encodes pictures on NVIDIA's NVENC: an [`Encoder`] driving an [`Nvidia`] session.
pub struct NvidiaEncoder(Encoder<sys::Session>);

impl NvidiaEncoder {
    /// The stream's parameter sets, as Annex B (H.264 and H.265), or its sequence header OBU
    /// (AV1).
    pub fn parameter_sets(&self) -> &[u8] {
        self.0.parameter_sets()
    }

    /// The codec encoded.
    pub fn codec(&self) -> Codec {
        self.0.codec()
    }

    /// As [`Encoder::push`].
    pub fn push(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.push(picture, out)
    }

    /// As [`Encoder::push_idr`].
    pub fn push_idr(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.0.push_idr(picture, out)
    }

    /// As [`Encoder::push_decoded`].
    pub fn push_decoded(
        &mut self,
        picture: &GpuPicture,
        idr: bool,
        out: &mut Vec<Packet>,
    ) -> Result<(), Error> {
        self.0.push_decoded(picture, idr, out)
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

/// Opens an NVENC session for `settings` in H.264 on the CUDA device numbered `device` from 0,
/// ready to take pictures, as [`open_codec`] does. Dropping the encoder before [`NvidiaEncoder::finish`] ends the stream and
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
    open_codec(Codec::H264, settings, device, limits)
}

/// Opens an NVENC session for `settings` in `codec` on the CUDA device numbered `device` from
/// 0, ready to take pictures of [`Codec::frame_bytes`] bytes. A GPU whose NVENC doesn't encode
/// the codec gives [`Error::NoCodec`]. An NVDEC decoder open on the same device shares its CUDA context,
/// so that [`NvidiaEncoder::push_decoded`] takes its pictures where they lie.
pub fn open_codec(
    codec: Codec,
    settings: Settings,
    device: u32,
    limits: &Limits,
) -> Result<NvidiaEncoder, Error> {
    let nvidia = Nvidia::open_codec_on(device, codec, &settings, limits)?;
    Encoder::with_codec(sys::Session(nvidia), codec, settings, limits).map(NvidiaEncoder)
}
