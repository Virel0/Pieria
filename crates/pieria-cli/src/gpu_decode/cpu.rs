//! H.264, H.265, AV1 and VP9 decoded on the processor by `pieria-h264`, `pieria-hevc`,
//! `pieria-av1dec` and `pieria-vp9`, VP8 by `pieria-vp8` ([`vp8`]), MPEG-2 by `pieria-mpeg2` ([`mpeg2`]) and MPEG-4 Part 2 by
//! `pieria-mpeg4` ([`mpeg4`]), behind the interface the GPU decoders share ([`CpuDecoder`]), and when a stream goes to it: with `--api cpu`, or with
//! `auto` where the machine has no GPU interface at all ([`chosen`]), and on every machine
//! H.264 of the kinds no GPU takes ([`deep`]), MPEG-2 wherever VA-API doesn't take it, MPEG-4 Part 2 and VP8; VP9
//! with `auto` where no GPU decodes it ([`super::vp9_choice::here`]);
//! `transcode` sends it more (docs/decisions/transcode.md,
//! docs/decisions/h264-cpu-path.md, docs/decisions/hevc-cpu-path.md,
//! docs/decisions/av1-cpu-path.md, docs/decisions/vp9-cpu-path.md).

use std::cell::OnceCell;
use std::time::Duration;

use pieria_core::{Limits, Threads};
use pieria_gpu::Gpu;
use pieria_gpu::decode::{Codec, Format, PPS_IDS, SPS_IDS, Stats, hevc};
use pieria_headers::h264;
use pieria_headers::hevc as h265;

use super::decoder::Decoder;
use super::hosted::Hosted;
use super::run::{Handover, Stopped};
use super::{Api, Sink};
use crate::Failure;

mod av1;
pub(crate) mod deep;
pub(crate) mod held;
pub(crate) mod mpeg2;
mod mpeg4;
mod sets;
mod vc1;
mod vp8;
mod vp9;

use av1::Av1;
use held::{HeldSink, frame, of_hevc, of_one_depth};
use mpeg2::Mpeg2;
use mpeg4::Mpeg4;
pub(crate) use sets::Sets;
use vc1::Vc1;
use vp8::Vp8;
use vp9::Vp9;

/// What the summary names as the device decoding on the processor.
const DEVICE: &str = "processor";

/// Why no GPU's interface takes MPEG-4 Part 2.
pub(crate) const NO_GPU_MPEG4: &str = "MPEG-4 Part 2 is decoded on the processor only";

/// Why no GPU's interface takes VP8: some decode it, but none is driven for it here.
pub(crate) const NO_GPU_VP8: &str = "VP8 is decoded on the processor only";

/// A GPU interface `auto` looks for before it decodes on the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interface {
    /// A render node, which VA-API would open: listed from the system's device files.
    RenderNode,
    /// NVIDIA's libraries for NVDEC.
    Nvdec,
    /// A Vulkan device that lists a video decoding operation.
    VulkanVideo,
}

/// Whether a stream of `codec` is decoded on the processor, as `api` asks: always for H.264,
/// H.265 and AV1 with `--api cpu`, which refuses other codecs (status 4); with `auto`, those
/// three with no `--device` where `present` finds none of the GPU interfaces, asked the cheapest
/// first and only until one is found. A choice made before decoding starts: a GPU that fails part
/// way never hands a stream to the processor. VP9 under `auto` is
/// settled apart ([`super::vp9_choice::here`]). MPEG-2 goes to it too, but where
/// `transcode` settled on VA-API or NVDEC before asking: naming a GPU's interface for it is refused.
pub(crate) fn chosen(
    api: Api,
    codec: Codec,
    device: Option<usize>,
    present: &dyn Fn(Interface) -> bool,
) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Cpu, Codec::H264 | Codec::H265 | Codec::Av1 | Codec::Vp9) => Ok(true),
        (Api::Auto | Api::Cpu, Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 | Codec::Vc1) => Ok(true),
        (_, Codec::Mpeg4) => Err(Failure::new(4, NO_GPU_MPEG4)),
        (_, Codec::Vp8) => Err(Failure::new(4, NO_GPU_VP8)),
        (Api::Vaapi, Codec::Mpeg2) => Err(Failure::new(4, super::vaapi::NO_MPEG2)),
        (_, Codec::Mpeg2) => Err(Failure::new(
            4,
            "MPEG-2 isn't decoded through this interface",
        )),
        (Api::Auto, Codec::H264 | Codec::H265 | Codec::Av1) if device.is_none() => {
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

/// The refusal of a codec no decoder here takes.
fn undecoded() -> Failure {
    Failure::new(
        4,
        "--api cpu decodes only H.264, H.265, AV1, VP8 and VP9 (and MPEG-2 and MPEG-4 Part 2 for stills and transcode) so far",
    )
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

/// Where frames decoded on the processor are processed: where Vulkan is opened, and the
/// device's number in the order `pieria gpu` lists them.
pub(crate) type Host<'g> = (&'g OnceCell<Gpu>, usize);

/// Where frames decoded on the processor are processed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// On the processor, which only scales them and changes 10 bits to 8.
    Here,
    /// On the Vulkan device of this number, in the order `pieria gpu` lists them.
    Device(usize),
    /// By the VA-API driver of the render node of this number, or of the first that does it, which
    /// gives them another size or bit depth and nothing else ([`super::vaapi::plain`]).
    Vaapi(Option<usize>),
}

/// The same, with where Vulkan is opened if it is a device.
type Hosting<'g> = (&'g OnceCell<Gpu>, Place);

/// `cpu` as the jobs take a decoder, its frames, NV12 or P010, processed on `host` if there is
/// one ([`Hosted`]).
fn decoder<'g>(cpu: CpuDecoder<'g>, host: Option<Hosting<'g>>, limits: &Limits) -> Decoder<'g> {
    let cpu = Decoder::Cpu(Box::new(cpu));
    match host {
        Some((vulkan, place)) => {
            Decoder::Hosted(Box::new(Hosted::placed(cpu, vulkan, place, limits)))
        }
        None => cpu,
    }
}

/// Runs `body` with Pieria's decoder of `codec` on the processor, on `threads`, or if none as
/// many as the decoder takes by default, its frames processed on `host` if there is one.
pub(crate) fn with_decoder<R>(
    codec: Codec,
    (threads, limits): (Option<Threads>, &Limits),
    host: Option<Host<'_>>,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let host = host.map(|(vulkan, device)| (vulkan, Place::Device(device)));
    with_decoder_at(codec, (threads, limits), host, body)
}

/// [`with_decoder`], the frames processed at the place `host` says.
pub(crate) fn with_decoder_at<R>(
    codec: Codec,
    (threads, limits): (Option<Threads>, &Limits),
    host: Option<Hosting<'_>>,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let ran = match codec {
        Codec::H264 => {
            let threads = threads.unwrap_or_else(pieria_h264::default_threads);
            pieria_h264::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::H265 => {
            let threads = threads.unwrap_or_else(pieria_hevc::default_threads);
            pieria_hevc::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Av1 => {
            let threads = threads.unwrap_or_else(pieria_av1dec::default_threads);
            pieria_av1dec::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Mpeg2 => {
            let threads = threads.unwrap_or_else(free_threads);
            pieria_mpeg2::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Mpeg4 => {
            let threads = threads.unwrap_or_else(free_threads);
            pieria_mpeg4::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Vp8 => {
            let threads = threads.unwrap_or_else(pieria_vp8::default_threads);
            pieria_vp8::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Vp9 => {
            let threads = threads.unwrap_or_else(pieria_vp9::default_threads);
            pieria_vp9::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
        Codec::Vc1 => {
            let threads = threads.unwrap_or_else(pieria_vc1::default_threads);
            pieria_vc1::decode_threaded(threads, *limits, |d| {
                body(&mut decoder(CpuDecoder::new(d, limits), host, limits))
            })
        }
    };
    ran.map_err(|e| Stopped::from(crate::failure(e)))?
}

/// How many threads MPEG-2 and MPEG-4 Part 2 decode on where the caller gives no count: the
/// processors free, or where the system doesn't report them (no `/proc`), what the processor offers
/// up to 8 (`docs/benchmarks/2026-12-28-stills-threads.md`).
pub(crate) fn free_threads() -> Threads {
    if cfg!(target_os = "linux") {
        return Threads::free();
    }
    Threads::new(std::thread::available_parallelism().map_or(1, |n| n.get().min(8)))
}

/// One of Pieria's decoders on the processor, with what its stream has said of its format.
pub(crate) enum Engine<'a> {
    H264(&'a mut pieria_h264::Decoder, Sets<h264::Sps>),
    H265(&'a mut pieria_hevc::Decoder, Sets<h265::Sps>),
    /// Boxed, as its stream's state is large.
    Av1(Box<Av1<'a>>),
    Mpeg2(Box<Mpeg2<'a>>),
    Mpeg4(Box<Mpeg4<'a>>),
    Vp8(Vp8<'a>),
    Vp9(Box<Vp9<'a>>),
    Vc1(Box<Vc1<'a>>),
}

impl<'a> From<&'a mut pieria_vc1::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_vc1::Decoder) -> Self {
        Self::Vc1(Box::new(Vc1::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_h264::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_h264::Decoder) -> Self {
        Self::H264(decoder, Sets::new(SPS_IDS, PPS_IDS))
    }
}

impl<'a> From<&'a mut pieria_hevc::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_hevc::Decoder) -> Self {
        Self::H265(decoder, Sets::new(hevc::SPS_IDS, hevc::PPS_IDS))
    }
}

impl<'a> From<&'a mut pieria_av1dec::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_av1dec::Decoder) -> Self {
        Self::Av1(Box::new(Av1::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_mpeg2::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_mpeg2::Decoder) -> Self {
        Self::Mpeg2(Box::new(Mpeg2::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_mpeg4::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_mpeg4::Decoder) -> Self {
        Self::Mpeg4(Box::new(Mpeg4::new(decoder)))
    }
}

impl<'a> From<&'a mut pieria_vp9::Decoder> for Engine<'a> {
    fn from(decoder: &'a mut pieria_vp9::Decoder) -> Self {
        Self::Vp9(Box::new(Vp9::new(decoder)))
    }
}

/// A decoder of Pieria's on the processor, as the GPU decoders are used: it takes NAL units, or
/// AV1's temporal units, VP8's and VP9's chunks, or MPEG-2 or MPEG-4 Part 2 a frame of the file's at a time, hands on NV12 or P010 frames
/// in output order with their tags, and describes the stream by the first picture's sequence, as a GPU session is opened for it.
pub(crate) struct CpuDecoder<'a> {
    engine: Engine<'a>,
    limits: Limits,
    /// The first picture's format, once a slice of it is taken; the other
    /// codecs' are their engines'.
    format: Option<Format>,
    /// Whether H.264's and H.265's frames stay where the decoder holds them.
    in_place: bool,
}

impl<'a> CpuDecoder<'a> {
    /// Wraps `decoder`, at the start of a stream; `limits` bound the parameter sets read.
    pub(crate) fn new(decoder: impl Into<Engine<'a>>, limits: &Limits) -> Self {
        Self {
            engine: decoder.into(),
            limits: *limits,
            format: None,
            in_place: false,
        }
    }

    /// Leaves the frames of H.264 and H.265 where the decoder holds them, for a sink that takes
    /// them there ([`CpuDecoder::push_held`]); other codecs' come whole all the same.
    pub(crate) fn set_in_place(&mut self) {
        match &mut self.engine {
            Engine::H264(d, _) => d.set_in_place(true),
            Engine::H265(d, _) => d.set_in_place(true),
            _ => return,
        }
        self.in_place = true;
    }

    /// Has VP8's, VP9's, AV1's and MPEG-4 Part 2's frames read out only where `wanted`, asked just before each is handed on,
    /// says so: the others come with no samples (`data` empty), as VA-API's do. The other codecs' come
    /// whole all the same.
    pub(crate) fn set_wanted(&mut self, wanted: impl FnMut() -> bool + 'static) {
        match &mut self.engine {
            Engine::Vp8(d) => d.set_wanted(wanted),
            Engine::Vp9(d) => d.set_wanted(wanted),
            Engine::Av1(d) => d.set_wanted(Box::new(wanted)),
            Engine::Mpeg4(d) => d.set_wanted(Box::new(wanted)),
            Engine::H264(..) | Engine::H265(..) | Engine::Mpeg2(_) | Engine::Vc1(_) => {}
        }
    }

    /// Leaves VP8's and VP9's chroma out, mid-grey; other codecs' is decoded all the same.
    pub(crate) fn set_luma_only(&mut self) {
        match &mut self.engine {
            Engine::Vp8(d) => d.set_luma_only(),
            Engine::Vp9(d) => d.set_luma_only(),
            _ => {}
        }
    }

    /// Takes the next NAL unit or temporal unit, handing frames to `sink` in output order.
    pub(crate) fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.push_held(nal, &mut |f, _| sink(f))
    }

    /// Ends the stream, handing on the frames left.
    pub(crate) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.finish_held(&mut |f, _| sink(f))
    }

    /// [`CpuDecoder::push`] for a sink that takes frames where they are.
    pub(crate) fn push_held(&mut self, nal: &[u8], sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        let held = self.in_place;
        match &mut self.engine {
            Engine::H264(d, sets) => {
                of_one_depth(self.format, (sink, held), |out| d.push(nal, out))?;
                if self.format.is_none() {
                    // A slice passed over begins no picture, and says nothing of the first.
                    self.format = sets.h264(nal, &self.limits).filter(|_| d.in_picture());
                }
            }
            Engine::H265(d, sets) => {
                let before = passed_over(d.stats());
                d.push(nal, &mut |f| of_hevc(f, (sink, held)))?;
                if self.format.is_none() {
                    // A picture passed over isn't the first, as where a stream starts part way.
                    self.format = sets
                        .h265(nal, &self.limits)
                        .filter(|_| passed_over(d.stats()) == before);
                }
            }
            Engine::Av1(d) => d.push(nal, &self.limits, &mut |f| sink(f, None))?,
            Engine::Mpeg2(d) => d.push(nal, &self.limits, &mut |f| sink(f, None))?,
            Engine::Vc1(d) => d.push(nal, &self.limits, &mut |f| sink(f, None))?,
            Engine::Mpeg4(d) => d.push(nal, &self.limits, &mut |f| sink(f, None))?,
            Engine::Vp8(d) => d.push(nal, &mut |f| sink(f, None))?,
            Engine::Vp9(d) => d.push(nal, &mut |f| sink(f, None))?,
        }
        Ok(())
    }

    /// [`CpuDecoder::finish`] for a sink that takes frames where they are.
    pub(crate) fn finish_held(&mut self, sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        let held = self.in_place;
        match &mut self.engine {
            Engine::H264(d, _) => of_one_depth(self.format, (sink, held), |out| d.finish(out))?,
            Engine::H265(d, _) => d.finish(&mut |f| of_hevc(f, (sink, held)))?,
            Engine::Av1(d) => d.finish(&mut |f| sink(f, None))?,
            Engine::Mpeg2(d) => d.finish(&self.limits, &mut |f| sink(f, None))?,
            Engine::Vc1(d) => d.finish(&self.limits, &mut |f| sink(f, None))?,
            Engine::Mpeg4(d) => d.finish(&self.limits, &mut |f| sink(f, None))?,
            Engine::Vp8(d) => d.finish(&mut |f| sink(f, None))?,
            Engine::Vp9(d) => d.finish(&mut |f| sink(f, None))?,
        }
        Ok(())
    }

    /// The first picture's format, once a slice of it is taken.
    pub(crate) fn format(&self) -> Option<Format> {
        match &self.engine {
            Engine::Av1(d) => d.format(),
            Engine::Mpeg2(d) => d.format(),
            Engine::Vc1(d) => d.format(),
            Engine::Mpeg4(d) => d.format(),
            Engine::Vp8(d) => d.format(),
            Engine::Vp9(d) => d.format(),
            Engine::H264(..) | Engine::H265(..) => self.format,
        }
    }

    /// What the stream held besides its pictures, as the GPU decoders count it.
    pub(crate) fn stats(&self) -> Stats {
        match &self.engine {
            Engine::H264(d, _) => {
                let s = d.stats();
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
            Engine::H265(d, _) => {
                let s = d.stats();
                Stats {
                    pictures: s.pictures,
                    skipped_slices: s.skipped_slices,
                    dropped_pictures: s.dropped_pictures,
                    skipped_pictures: s.skipped_pictures,
                    missing_references: s.missing_references,
                    redundant_slices: 0,
                    grain_left_out: 0,
                }
            }
            Engine::Av1(d) => d.stats(),
            Engine::Mpeg2(d) => d.stats(),
            Engine::Vc1(d) => d.stats(),
            Engine::Mpeg4(d) => d.stats(),
            Engine::Vp8(d) => d.stats(),
            Engine::Vp9(d) => d.stats(),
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
        match &mut self.engine {
            Engine::H264(d, _) => d.set_tag(tag),
            Engine::H265(d, _) => d.set_tag(tag),
            Engine::Av1(d) => d.set_tag(tag),
            Engine::Mpeg2(d) => d.set_tag(tag),
            Engine::Vc1(d) => d.set_tag(tag),
            Engine::Mpeg4(d) => d.set_tag(tag),
            Engine::Vp8(d) => d.set_tag(tag),
            Engine::Vp9(d) => d.set_tag(tag),
        }
    }
}

/// The slice segments and pictures an H.265 stream's decoder has passed over.
fn passed_over(s: pieria_hevc::Stats) -> u64 {
    s.skipped_slices + s.skipped_pictures + s.dropped_pictures
}

impl From<pieria_h264::DecodeError> for Stopped {
    fn from(e: pieria_h264::DecodeError) -> Self {
        match e {
            pieria_h264::DecodeError::Stream(e) => stopped(e),
            pieria_h264::DecodeError::Write(kind) => unwritten(kind),
        }
    }
}

impl From<pieria_hevc::DecodeError> for Stopped {
    fn from(e: pieria_hevc::DecodeError) -> Self {
        match e {
            pieria_hevc::DecodeError::Stream(e) => stopped(e),
            pieria_hevc::DecodeError::Write(kind) => unwritten(kind),
        }
    }
}

/// Why a decoder on the processor stopped at the stream, with the exit status `pieria decode`
/// gives (4 for what it doesn't decode). A picture it doesn't decode may come part way, after
/// frames were written: `gpu-decode` then removes its output.
fn stopped(e: pieria_core::Error) -> Stopped {
    let refused = matches!(e, pieria_core::Error::Unsupported { .. });
    Stopped {
        failure: crate::failure(e),
        handover: Handover::No,
        discard_output: refused,
    }
}

/// A decoder on the processor whose frame couldn't be written: status 1.
fn unwritten(kind: std::io::ErrorKind) -> Stopped {
    Failure::new(1, format!("can't write the output: {kind}")).into()
}

#[cfg(test)]
mod tests;
