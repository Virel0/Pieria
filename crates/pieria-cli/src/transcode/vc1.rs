//! Where `auto` decodes VC-1 for `pieria transcode`: through NVDEC, the one interface a stream
//! of it was seen to decode exactly through, and only its Advanced profile
//! (docs/decisions/gpu-vc1-decode.md). Vulkan Video has no VC-1, and no VA-API driver was seen
//! to decode it exactly, so none comes before NVDEC.

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vc1::Stream;
use pieria_headers::vc1::{PictureType, Profile};
use pieria_remux::{Elementary, each_packet};

use super::video::Input;
use crate::gpu_decode::nvdec::Api;
use crate::{Failure, failure};

/// Why `auto` doesn't take a Simple or Main profile stream where NVDEC is: it starts as the
/// refusal where no interface takes VC-1 does.
pub(crate) const ADVANCED_ONLY: &str = "VC-1 is decoded only with --api vaapi or --api nvdec \
     outside its Advanced profile: auto takes that one alone through NVDEC, which wasn't seen to \
     decode the Simple and Main profiles exactly";

/// The interface `auto` decodes a VC-1 stream of `profile` (the probe's number for it)
/// through: NVDEC, on CUDA's first device, where `nvdec_present` says NVIDIA's libraries load
/// and no `--device` is given (`device`: under `auto` it numbers Vulkan's devices, which says
/// nothing of CUDA's); refused (status 4) there for a profile other than Advanced. Elsewhere
/// `auto` stays, which no interface takes VC-1 for. `nvdec_present` is asked only when the
/// answer depends on it.
pub(crate) fn auto(
    device: Option<usize>,
    profile: Option<u32>,
    nvdec_present: &dyn Fn() -> bool,
) -> Result<Api, Failure> {
    if device.is_some() || !nvdec_present() {
        return Ok(Api::Auto);
    }
    if profile != Some(u32::from(Profile::Advanced.number())) {
        return Err(Failure::new(4, ADVANCED_ONLY));
    }
    Ok(Api::Nvdec)
}

/// The most frames [`delayed`] reads to tell what a track's timestamps are.
const SCANNED: usize = 120;

/// What the first frames of a VC-1 track say of its timestamps, as they're read in order.
#[derive(Default)]
pub(crate) struct Scan {
    /// The frame before's timestamp.
    last: Option<i64>,
    /// Whether a timestamp came before the one before it.
    pub(crate) back: bool,
    /// Whether a B or BI picture came.
    pub(crate) b_pictures: bool,
    read: usize,
}

impl Scan {
    /// Takes the next frame's timestamp, and whether its picture is a B or BI picture; whether
    /// to read another.
    pub(crate) fn take(&mut self, time: i64, b_picture: bool) -> ControlFlow<()> {
        self.back |= self.last.is_some_and(|last| time < last);
        self.b_pictures |= b_picture;
        self.last = Some(time);
        self.read += 1;
        // A timestamp going back settles it: they're presentation times.
        if self.back || self.read >= SCANNED {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    /// Whether the timestamps are decoding times a frame ahead of the pictures' times: none
    /// went back though the stream has B pictures, whose anchors are decoded before them and
    /// shown after.
    pub(crate) fn delayed(&self) -> bool {
        !self.back && self.b_pictures
    }
}

/// Whether `input`'s Matroska timestamps are decoding times that run a frame ahead of its
/// pictures' times, from its first [`SCANNED`] frames read from where decoding starts.
/// Matroska stores VC-1 as it stores video from AVI files, and ffmpeg writes such a track's
/// timestamps in decoding order, each anchor's a frame before it is shown where the stream has
/// B pictures, and reads them as decoding times (docs/observations/transcode-nvdec.md); a
/// writer that stores presentation times gives a stream with B pictures timestamps that go
/// back. A stream without B pictures in those frames is shown as it is decoded either way.
/// The frames are read with the decoders' own front end, without a GPU; one it refuses ends
/// the reading, as the decoder then says why.
pub(crate) fn delayed(input: &Input<'_>, limits: &Limits) -> Result<bool, Failure> {
    let elementary = Elementary::new(input.file, input.stream).map_err(failure)?;
    let mut front = Stream::new(limits);
    let mut steps = Vec::new();
    for unit in elementary.config() {
        if front.push(unit, &mut steps).is_err() {
            return Ok(false);
        }
    }
    let mut scan = Scan::default();
    let (source, file) = (input.source, input.file);
    each_packet(source, file, &input.tracks, input.start, limits, |packet| {
        steps.clear();
        let pushed = elementary.units(&packet.data).map(|units| {
            units
                .iter()
                .try_for_each(|unit| front.push(unit, &mut steps))
        });
        if !matches!(pushed, Ok(Ok(()))) {
            return Ok(ControlFlow::Break(()));
        }
        // An Advanced profile frame is read when the next one starts: a step late, which the
        // count of frames allows for.
        let b_picture = steps.iter().any(|step| match step {
            Step::Decode(job) => matches!(job.header.kind, PictureType::B | PictureType::Bi),
            _ => false,
        });
        Ok(scan.take(packet.pts, b_picture))
    })
    .map_err(failure)?;
    Ok(scan.delayed())
}

#[cfg(test)]
mod tests;
