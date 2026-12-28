//! Encoding video through VA-API, a segment at a time (`docs/decisions/gpu-encode-segments.md`
//! and `docs/decisions/gpu-vaapi-encode.md`): H.264 High profile and H.265 Main from NV12
//! pictures in host memory, and H.265 Main 10 from P010 ([`Codec`]).
//!
//! [`open`] loads libva, finds a render node whose driver encodes the [`Settings`] (through
//! `VAEntrypointEncSlice`, or `VAEntrypointEncSliceLP` where that's all it offers), and opens a
//! session there. Each segment is a closed group of pictures: an IDR picture, then P pictures
//! each referring to the one before, led by the parameter sets, so it decodes on its own.
//! Where the driver takes packed headers, Pieria writes the parameter sets and slice headers
//! itself; otherwise the driver writes them and Pieria checks what it wrote ([`Headers`]).
//!
//! The encoding loop is safe code over a trait the libva session answers and tests answer
//! with made-up drivers; everything a driver hands back is checked as a file would be.

mod annex_b;
pub(crate) mod bits;
pub(crate) mod error;
mod h264;
mod hevc;
mod open;
pub(crate) mod params;
mod plan;
mod rate;
mod stream;
#[cfg(test)]
mod testing;
pub(crate) mod upload;

use pieria_core::Limits;
use pieria_gpu::encode::{SegmentStats, Settings};

pub use error::EncodeError;
pub use plan::{Codec, Headers, Plan};
pub use stream::Given;

use crate::lent::Picture;
use crate::sys::{EncodeSession, Libva};

/// An encoder on one render node, which encodes a segment at a time. After a failure it
/// refuses further segments.
pub struct Encoder {
    encoding: stream::Encoding<EncodeSession>,
    name: String,
}

impl Encoder {
    /// The render node and its driver's description of itself.
    pub fn device_name(&self) -> &str {
        &self.name
    }

    /// The plan the encoder carries out.
    pub fn plan(&self) -> &Plan {
        self.encoding.plan()
    }

    /// The parameter sets every segment starts with, as Annex B: Pieria's, or the driver's once
    /// the first segment has been encoded.
    pub fn parameter_sets(&self) -> &[u8] {
        self.encoding.parameter_sets()
    }

    /// Encodes one segment of up to the planned number of pictures, each read by `next`, which
    /// fills an NV12 or P010 picture of the planned size (the luma plane, then Cb and Cr
    /// interleaved at half size) and says whether it did; it says no at the end of the input. The segment is
    /// written to `out` as an Annex B byte stream.
    pub fn encode_segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.encoding.encode_segment(next, out)
    }

    /// Encodes one segment as [`Encoder::encode_segment`] does, each picture in a buffer of
    /// `next`'s own: `next` is lent the encoder's, of a picture's size, and may put another of
    /// the same size in its place, which saves copying the picture.
    pub fn encode_segment_from_buffers(
        &mut self,
        next: &mut dyn FnMut(&mut Vec<u8>) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.encoding.encode_segment_from_buffers(next, out)
    }

    /// Encodes one segment as [`Encoder::encode_segment_from_buffers`] does, where `next` may
    /// give a picture a decoder lent instead ([`Picture`]). One on the encoder's own device
    /// ([`open_beside`]) that lies as the encoder reads pictures is encoded from the decoder's
    /// surface, and dropped once its bitstream has been read; at most three are held at once.
    /// Any other is copied through host memory.
    pub fn encode_segment_from(
        &mut self,
        next: &mut dyn FnMut(&mut Vec<u8>) -> std::io::Result<Given<Picture>>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.encoding.encode_segment_from(next, out)
    }
}

/// Opens an encoder for `settings` in `codec` on the render node numbered `device` (in the
/// order `pieria gpu` lists them), or on the first whose driver encodes them. `limits` bound the
/// buffers the encoder keeps.
pub fn open(
    codec: Codec,
    device: Option<usize>,
    settings: &Settings,
    limits: &Limits,
) -> Result<Encoder, EncodeError> {
    open_with(codec, (device, None), settings, limits, false)
}

/// As [`open`], for pictures a decoder lends, of which `picture` is one: on the same render node
/// the encoder shares the decoder's device, so it can encode them where they are.
pub fn open_beside(
    codec: Codec,
    (device, picture): (Option<usize>, &Picture),
    settings: &Settings,
    limits: &Limits,
) -> Result<Encoder, EncodeError> {
    open_with(codec, (device, Some(picture)), settings, limits, false)
}

/// As [`open`], but with the driver writing the parameter sets and slice headers even where it
/// takes packed headers: for checking that path on drivers that take both.
#[doc(hidden)]
pub fn open_with_driver_headers(
    codec: Codec,
    device: Option<usize>,
    settings: &Settings,
    limits: &Limits,
) -> Result<Encoder, EncodeError> {
    open_with(codec, (device, None), settings, limits, true)
}

fn open_with(
    codec: Codec,
    (device, beside): (Option<usize>, Option<&Picture>),
    settings: &Settings,
    limits: &Limits,
    driver_headers: bool,
) -> Result<Encoder, EncodeError> {
    let va = Libva::load().map_err(|_| EncodeError::NoLibrary)?;
    let (nodes, _) = crate::nodes::list();
    let chosen: Vec<_> = match device {
        Some(index) => vec![
            nodes
                .get(index)
                .ok_or_else(|| error::unsupported("there's no render node of that number"))?,
        ],
        None => nodes.iter().collect(),
    };
    let (session, plan, name) = open::first_that_works(chosen, |node| {
        open::open_on((&va, beside), node, codec, settings, driver_headers, limits)
    })?;
    let encoding = stream::Encoding::new(session, plan, limits)?;
    Ok(Encoder { encoding, name })
}
