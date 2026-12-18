//! H.264 decoded on the processor by `pieria-h264`, behind the interface the GPU decoders share
//! ([`CpuDecoder`]), and when a stream goes to it ([`chosen`]): with `--api cpu`, or with `auto`
//! where the machine has no GPU interface at all (docs/decisions/h264-cpu-path.md).

use std::time::Duration;

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, Format, Frame, PPS_IDS, SPS_IDS, Stats, h264_format};
use pieria_h264::DecodeError;
use pieria_headers::h264::{Sps, parse_sequence, picture_ids, slice_pps_id};

use super::run::{Handover, Stopped};
use super::{Api, Sink};
use crate::Failure;

/// What the summary names as the device decoding on the processor.
const DEVICE: &str = "processor";

/// A GPU interface `auto` looks for before it decodes H.264 on the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interface {
    /// A render node, which VA-API would open: listed from the system's device files.
    RenderNode,
    /// NVIDIA's libraries for NVDEC.
    Nvdec,
    /// A Vulkan device that lists a video decoding operation.
    VulkanVideo,
}

/// Whether a stream of `codec` is decoded on the processor, as `api` asks: always for H.264
/// with `--api cpu`, which refuses every other codec (status 4); with `auto`, H.264 with no
/// `--device` where `present` finds none of the GPU interfaces, asked the cheapest first and
/// only until one is found. A choice made before decoding starts: a GPU that fails part way
/// never hands a stream to the processor.
pub(crate) fn chosen(
    api: Api,
    codec: Codec,
    device: Option<usize>,
    present: &dyn Fn(Interface) -> bool,
) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Cpu, Codec::H264) => Ok(true),
        (Api::Cpu, Codec::H265 | Codec::Av1 | Codec::Vp9) => Err(Failure::new(
            4,
            "--api cpu decodes only H.264 (and MPEG-2 for stills) so far",
        )),
        (Api::Auto, Codec::H264) if device.is_none() => {
            let interfaces = [
                Interface::RenderNode,
                Interface::Nvdec,
                Interface::VulkanVideo,
            ];
            Ok(!interfaces.into_iter().any(present))
        }
        _ => Ok(false),
    }
}

/// Whether this machine has `interface`, without opening any GPU's driver for work: the render
/// nodes are read from the system's device files, NVIDIA's libraries are loaded and let go, and
/// Vulkan is asked what its devices offer, as `pieria gpu` asks.
pub(crate) fn present(interface: Interface, limits: &Limits) -> bool {
    match interface {
        Interface::RenderNode => !pieria_vaapi::render_nodes().is_empty(),
        Interface::Nvdec => pieria_nvenc::nvdec::present(),
        Interface::VulkanVideo => pieria_gpu::capabilities(limits).devices.iter().any(|d| {
            d.video.iter().any(|o| {
                o.operation.starts_with("decode-") && o.extension && !o.profiles.is_empty()
            })
        }),
    }
}

/// Pieria's H.264 decoder on the processor, as the GPU decoders are used: it takes NAL units,
/// hands on NV12 frames in output order with their tags, and describes the stream by the
/// first picture's sequence, as a GPU session is opened for it.
pub(crate) struct CpuDecoder<'a> {
    decoder: &'a mut pieria_h264::Decoder,
    limits: Limits,
    /// The sequence parameter sets sent, by ID, and the one each picture parameter set names.
    sequences: Vec<Option<Sps>>,
    pictures: Vec<Option<u8>>,
    /// The first picture's format, once a slice is taken.
    format: Option<Format>,
}

impl<'a> CpuDecoder<'a> {
    /// Wraps `decoder`, at the start of a stream; `limits` bound the parameter sets read.
    pub(crate) fn new(decoder: &'a mut pieria_h264::Decoder, limits: &Limits) -> Self {
        Self {
            decoder,
            limits: *limits,
            sequences: vec![None; SPS_IDS],
            pictures: vec![None; PPS_IDS],
            format: None,
        }
    }

    /// Takes the next NAL unit, handing frames to `sink` in output order.
    pub(crate) fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        let kind = nal.first().filter(|&&h| h & 0x80 == 0).map(|h| h & 0x1F);
        self.keep_set(kind, nal);
        self.decoder
            .push(nal, &mut |f| sink(&as_frame(f)))
            .map_err(failure)?;
        if self.format.is_none() && matches!(kind, Some(1 | 5)) {
            self.format = self.format_of(nal);
        }
        Ok(())
    }

    /// Ends the stream, handing on the frames left.
    pub(crate) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.decoder
            .finish(&mut |f| sink(&as_frame(f)))
            .map_err(failure)
    }

    /// Keeps what a parameter set of type `kind` says that the format needs: a sequence
    /// parameter set whole, a picture parameter set's sequence's ID.
    fn keep_set(&mut self, kind: Option<u8>, nal: &[u8]) {
        match kind {
            Some(7) => {
                let Ok(sps) = parse_sequence(nal, &self.limits) else {
                    return;
                };
                let id = usize::from(sps.seq_parameter_set_id);
                if let Some(at) = self.sequences.get_mut(id) {
                    *at = Some(sps);
                }
            }
            Some(8) => {
                let Ok((pps, sps)) = picture_ids(nal) else {
                    return;
                };
                if let Some(at) = self.pictures.get_mut(usize::from(pps)) {
                    *at = Some(sps);
                }
            }
            _ => {}
        }
    }

    /// The format of the sequence slice `nal` is in, as the sets sent so far say.
    fn format_of(&self, nal: &[u8]) -> Option<Format> {
        let pps = slice_pps_id(nal).ok()?;
        let sps = (*self.pictures.get(usize::from(pps))?)?;
        let sequence = self.sequences.get(usize::from(sps))?.as_ref()?;
        h264_format(sequence).ok()
    }

    /// The first picture's format, once a slice of it is taken.
    pub(crate) fn format(&self) -> Option<Format> {
        self.format
    }

    /// What the stream held besides its pictures, as the GPU decoders count it.
    pub(crate) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: s.skipped_slices,
            dropped_pictures: s.dropped_pictures,
            skipped_pictures: 0,
            missing_references: s.missing_references,
            redundant_slices: s.redundant_slices,
            grain_left_out: 0,
        }
    }

    /// No session is opened on the processor.
    pub(crate) fn setup_time(&self) -> Duration {
        Duration::ZERO
    }

    /// The processor, named as the summary names a device.
    pub(crate) fn device_name(&self) -> Option<&str> {
        Some(DEVICE)
    }

    /// Tags the units that follow, as the GPU decoders do.
    pub(crate) fn set_tag(&mut self, tag: Option<u64>) {
        self.decoder.set_tag(tag);
    }
}

/// A frame of the processor's decoder as the GPU decoders hand theirs on: the same NV12 layout.
fn as_frame<'f>(f: &pieria_h264::Frame<'f>) -> Frame<'f> {
    Frame {
        size: f.size,
        data: f.data,
        order: f.order,
        tag: f.tag,
    }
}

/// The exit status and message for an error of the processor's decoder: as `pieria decode`
/// gives them (4 for what it doesn't decode), and 1 where writing failed. A picture it doesn't
/// decode may come part way, after frames were written: `gpu-decode` then removes its output.
fn failure(e: DecodeError) -> Stopped {
    let refused = matches!(
        e,
        DecodeError::Stream(pieria_core::Error::Unsupported { .. })
    );
    let failure = match e {
        DecodeError::Stream(e) => crate::failure(e),
        DecodeError::Write(kind) => Failure::new(1, format!("can't write the output: {kind}")),
    };
    Stopped {
        failure,
        handover: Handover::No,
        discard_output: refused,
    }
}

#[cfg(test)]
mod tests;
