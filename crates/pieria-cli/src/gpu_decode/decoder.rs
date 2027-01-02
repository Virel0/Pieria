//! A decoder of any codec through any interface: Vulkan Video, VA-API, NVDEC, or H.264,
//! H.265 and AV1 on the processor.

use std::time::Duration;

use pieria_gpu::decode::{DecodeError, Format, Stats};
use pieria_gpu::picture::Process;
use pieria_gpu::{Av1Decoder, H264Decoder, HevcDecoder, Vp9Decoder};
use pieria_nvenc::nvdec::{
    Av1Decoder as NvdecAv1Decoder, H264Decoder as NvdecH264Decoder,
    HevcDecoder as NvdecHevcDecoder, Lending, Mpeg2Decoder as NvdecMpeg2Decoder,
    Vc1Decoder as NvdecVc1Decoder, Vp9Decoder as NvdecVp9Decoder,
};

use pieria_gpu::picture::burn::Overlays;

use super::cpu::CpuDecoder;
use super::cpu::held::HeldSink;
use super::hosted::Hosted;
use super::run::{Backend, Stopped};
use super::{Sink, failure, nvdec, vaapi};

mod following;

pub(crate) use following::Following;

/// A decoder of any codec, each a few kilobytes of state.
pub(crate) enum Decoder<'a> {
    H264(Box<H264Decoder<'a>>),
    H265(Box<HevcDecoder<'a>>),
    Av1(Box<Av1Decoder<'a>>),
    Vp9(Box<Vp9Decoder<'a>>),
    VaH264(Box<pieria_vaapi::H264Decoder<'a>>),
    VaH265(Box<pieria_vaapi::HevcDecoder<'a>>),
    VaVc1(Box<pieria_vaapi::Vc1Decoder<'a>>),
    VaVp9(Box<pieria_vaapi::Vp9Decoder<'a>>),
    VaMpeg2(Box<pieria_vaapi::Mpeg2Decoder<'a>>),
    Nvdec(Box<NvdecAv1Decoder>),
    NvVc1(Box<NvdecVc1Decoder>),
    NvVp9(Box<NvdecVp9Decoder>),
    NvH264(Box<NvdecH264Decoder>),
    NvH265(Box<NvdecHevcDecoder>),
    NvMpeg2(Box<NvdecMpeg2Decoder>),
    /// A decoder that hands its pictures on in host memory, NVDEC's or the processor's, whose
    /// pictures may be processed on their way out.
    Hosted(Box<Hosted<'a>>),
    Cpu(Box<CpuDecoder<'a>>),
}

/// Calls the same method on any decoder.
macro_rules! either {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call,
            Decoder::H265($d) => $call,
            Decoder::Av1($d) => $call,
            Decoder::Vp9($d) => $call,
            Decoder::VaH264($d) => $call,
            Decoder::VaH265($d) => $call,
            Decoder::VaVc1($d) => $call,
            Decoder::VaVp9($d) => $call,
            Decoder::VaMpeg2($d) => $call,
            Decoder::Nvdec($d) => $call,
            Decoder::NvVc1($d) => $call,
            Decoder::NvVp9($d) => $call,
            Decoder::NvH264($d) => $call,
            Decoder::NvH265($d) => $call,
            Decoder::NvMpeg2($d) => $call,
            Decoder::Hosted($d) => $call,
            Decoder::Cpu($d) => $call,
        }
    };
}

impl Backend for Decoder<'_> {
    fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvVc1(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvVp9(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvH264(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvH265(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvMpeg2(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::Hosted(d) => d.push(nal, sink),
            Self::H264(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.push(nal, sink).map_err(Stopped::vulkan_av1),
            Self::Vp9(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::VaH264(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaVc1(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaVp9(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaMpeg2(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::Cpu(d) => d.push(nal, sink),
        }
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvVc1(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvVp9(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvH264(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvH265(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::NvMpeg2(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::Hosted(d) => d.finish(sink),
            Self::H264(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.finish(sink).map_err(Stopped::vulkan_av1),
            Self::Vp9(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::VaH264(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaVc1(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaVp9(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaMpeg2(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::Cpu(d) => d.finish(sink),
        }
    }
    fn push_held(&mut self, nal: &[u8], sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Cpu(d) => d.push_held(nal, sink),
            _ => self.push(nal, &mut |frame| sink(frame, None)),
        }
    }
    fn finish_held(&mut self, sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Cpu(d) => d.finish_held(sink),
            _ => self.finish(&mut |frame| sink(frame, None)),
        }
    }
}

impl<'a> Decoder<'a> {
    /// The interface it decodes through, as the summary names it.
    pub(crate) fn api(&self) -> &'static str {
        match self {
            Self::H264(_) | Self::H265(_) | Self::Av1(_) | Self::Vp9(_) => "vulkan",
            Self::VaH264(_)
            | Self::VaH265(_)
            | Self::VaVc1(_)
            | Self::VaVp9(_)
            | Self::VaMpeg2(_) => "vaapi",
            Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_) => "nvdec",
            Self::Hosted(d) => d.api(),
            Self::Cpu(_) => "cpu",
        }
    }
    pub(crate) fn format(&self) -> Option<Format> {
        either!(self, d => d.format())
    }
    pub(crate) fn stats(&self) -> Stats {
        either!(self, d => d.stats())
    }
    pub(crate) fn setup_time(&self) -> Duration {
        either!(self, d => d.setup_time())
    }
    pub(crate) fn device_name(&self) -> Option<&str> {
        either!(self, d => d.device_name())
    }
    /// Vulkan's number for the device decoding, once its session is open; none through VA-API
    /// or NVDEC, which number their own, nor on the processor.
    pub(crate) fn device_index(&self) -> Option<usize> {
        match self {
            Self::H264(d) => d.device_index(),
            Self::H265(d) => d.device_index(),
            Self::Av1(d) => d.device_index(),
            Self::Vp9(d) => d.device_index(),
            Self::VaH264(_)
            | Self::VaH265(_)
            | Self::VaVc1(_)
            | Self::VaVp9(_)
            | Self::VaMpeg2(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_)
            | Self::Hosted(_)
            | Self::Cpu(_) => None,
        }
    }
    /// Has Vulkan Video's decoders process each picture as `p` says, and the pictures of a decoder
    /// that hands them on in host memory processed on their way out ([`Hosted`]); VA-API's H.264,
    /// H.265, VP9 and MPEG-2 decoders change size and bit depth ([`vaapi::process`]); the others refuse.
    fn set_process(&mut self, p: Process) -> Result<(), DecodeError> {
        let more = || {
            let why = "VA-API changes only pictures' size and bit depth";
            DecodeError::Unsupported(why.to_owned())
        };
        match self {
            Self::H264(d) => d.set_process(Some(p)),
            Self::H265(d) => d.set_process(Some(p)),
            Self::Av1(d) => d.set_process(Some(p)),
            Self::Vp9(d) => d.set_process(Some(p)),
            Self::Hosted(d) => {
                d.set_process(p);
                Ok(())
            }
            Self::VaH264(d) => vaapi::process(&p)
                .map(|p| d.set_process(p))
                .ok_or_else(more),
            Self::VaH265(d) => vaapi::process(&p)
                .map(|p| d.set_process(p))
                .ok_or_else(more),
            Self::VaVp9(d) => vaapi::process(&p)
                .map(|p| d.set_process(p))
                .ok_or_else(more),
            Self::VaMpeg2(d) => vaapi::process(&p)
                .map(|p| d.set_process(p))
                .ok_or_else(more),
            Self::VaVc1(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_)
            | Self::Cpu(_) => Err(DecodeError::Unsupported(
                "only Vulkan Video's decoders and NVDEC's process pictures".to_owned(),
            )),
        }
    }
    /// Has Vulkan Video's decoders burn `overlays`' bitmaps into each picture, and NVDEC's
    /// pictures get them as they're processed ([`Hosted`]); the others refuse.
    fn set_overlays(&mut self, overlays: Box<dyn Overlays + 'a>) -> Result<(), DecodeError> {
        match self {
            Self::H264(d) => d.set_overlays(Some(overlays)),
            Self::H265(d) => d.set_overlays(Some(overlays)),
            Self::Av1(d) => d.set_overlays(Some(overlays)),
            Self::Vp9(d) => d.set_overlays(Some(overlays)),
            Self::Hosted(d) => d.set_overlays(overlays),
            Self::VaH264(_)
            | Self::VaH265(_)
            | Self::VaVc1(_)
            | Self::VaVp9(_)
            | Self::VaMpeg2(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_)
            | Self::Cpu(_) => {
                return Err(DecodeError::Unsupported(
                    "only Vulkan Video's decoders and NVDEC's burn subtitles in".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Has Vulkan Video's H.265 decoder turn each picture from Dolby Vision profile 5 into
    /// HDR10 with the RPU `reshaping` gives, or the processor take it as that says where it
    /// processes its pictures itself; the others refuse.
    #[cfg(feature = "dolby-vision-5")]
    pub(crate) fn set_reshaping(
        &mut self,
        reshaping: Box<dyn pieria_gpu::picture::dovi::Reshaping + 'a>,
    ) -> Result<(), DecodeError> {
        match self {
            Self::H265(d) => {
                d.set_reshaping(Some(reshaping));
                Ok(())
            }
            Self::Hosted(d) => d.set_reshaping(reshaping),
            _ => Err(DecodeError::Unsupported(super::dovi::NO_PASS.to_owned())),
        }
    }

    /// Whether the decoder tells what it was given for Dolby Vision profile 5 of the pictures that
    /// won't be put out: the processor's doesn't.
    #[cfg(feature = "dolby-vision-5")]
    pub(super) fn tells_unshown(&self) -> bool {
        !matches!(self, Self::Hosted(_))
    }

    /// Tells the decoder the number of the frame whose units come next, which the pictures they
    /// bring report: every decoder takes it, as `pieria transcode` times each one's pictures
    /// by it.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        match self {
            Self::H264(d) => d.set_tag(tag),
            Self::H265(d) => d.set_tag(tag),
            Self::Av1(d) => d.set_tag(tag),
            Self::Vp9(d) => d.set_tag(tag),
            Self::VaH264(d) => d.set_tag(tag),
            Self::VaH265(d) => d.set_tag(tag),
            Self::VaVc1(d) => d.set_tag(tag),
            Self::Cpu(d) => d.set_tag(tag),
            Self::NvVc1(d) => d.set_tag(tag),
            Self::VaVp9(d) => d.set_tag(tag),
            Self::VaMpeg2(d) => d.set_tag(tag),
            Self::NvVp9(d) => d.set_tag(tag),
            Self::NvH264(d) => d.set_tag(tag),
            Self::NvH265(d) => d.set_tag(tag),
            Self::NvMpeg2(d) => d.set_tag(tag),
            Self::Nvdec(d) => d.set_tag(tag),
            Self::Hosted(d) => d.set_tag(tag),
        }
    }

    /// Has NVDEC's VC-1 decoder tag each picture by its place in output order
    /// (`pieria_gpu::decode::vc1::Stream::tag_by_place`), for times read by place
    /// ([`super::container::Presented::by_place`]); whether it does. The other decoders' pictures
    /// keep their frames' tags.
    pub(crate) fn tag_by_place(&mut self) -> bool {
        match self {
            Self::NvVc1(d) => {
                d.tag_by_place();
                true
            }
            Self::Hosted(d) => d.inner_mut().tag_by_place(),
            _ => false,
        }
    }

    /// Has VA-API's decoders, and VP9's and AV1's on the processor, read out only the pictures
    /// `wanted` asks for, as it's asked just before each; the others read out every picture.
    pub(crate) fn set_wanted(&mut self, wanted: impl FnMut() -> bool + 'static) {
        match self {
            Self::VaH264(d) => d.set_wanted(Some(Box::new(wanted))),
            Self::VaH265(d) => d.set_wanted(Some(Box::new(wanted))),
            Self::VaVc1(d) => d.set_wanted(Some(Box::new(wanted))),
            Self::VaVp9(d) => d.set_wanted(Some(Box::new(wanted))),
            Self::VaMpeg2(d) => d.set_wanted(Some(Box::new(wanted))),
            Self::H264(_)
            | Self::H265(_)
            | Self::Av1(_)
            | Self::Vp9(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_) => {}
            Self::Cpu(d) => d.set_wanted(wanted),
            Self::Hosted(d) => d.inner_mut().set_wanted(wanted),
        }
    }

    /// Has the processor's VP9 decoder leave the chroma of its pictures out, mid-grey; the others
    /// decode it all the same.
    pub(crate) fn set_luma_only(&mut self) {
        if let Self::Cpu(d) = self {
            d.set_luma_only();
        }
    }

    /// Has H.264's and H.265's pictures decoded on the processor, with nothing done to them
    /// after, come where their decoder holds them ([`Backend::push_held`]), for a sink that
    /// writes them from there; the others come whole all the same.
    pub(crate) fn set_held(&mut self) {
        if let Self::Cpu(d) = self {
            d.set_in_place();
        }
    }

    /// Has interlaced pictures made whole before anything else is done to them, those of each
    /// segment, which start at `starts`, by themselves. Only pictures decoded on the processor to
    /// be processed are; the other decoders refuse.
    pub(crate) fn set_deinterlacing(&mut self, starts: Vec<i64>) -> Result<(), DecodeError> {
        match self {
            Self::Hosted(d) => d.set_deinterlacing(starts),
            _ => Err(DecodeError::Unsupported(
                super::NO_GPU_DEINTERLACES.to_owned(),
            )),
        }
    }

    /// Has `times` tell when pictures are shown, in nanoseconds, by their tags: for
    /// [`Decoder::set_deinterlacing`] alone.
    pub(crate) fn set_times(&mut self, times: super::hosted::Times) {
        if let Self::Hosted(d) = self {
            d.set_times(times);
        }
    }

    /// Has pictures on the processor handed over through `buffers` rather than copied, where they
    /// can be.
    pub(crate) fn set_buffers(&mut self, buffers: std::rc::Rc<super::hosted::Buffers>) {
        match self {
            Self::Hosted(d) => d.set_buffers(buffers),
            Self::Cpu(d) => d.set_buffers(buffers),
            _ => {}
        }
    }

    /// Has VA-API's H.264, H.265 and MPEG-2 decoders lend their pictures to `to` on the GPU rather than
    /// read them out, where it may hold `spare` at once; each then reaches the sink without
    /// samples, right after; and so the pictures decoded on the processor that VA-API processes.
    /// Whether it does: the other decoders' pictures come in host memory.
    pub(crate) fn set_lending(
        &mut self,
        spare: usize,
        to: impl FnMut(pieria_vaapi::Picture) + 'static,
    ) -> bool {
        match self {
            Self::VaH264(d) => d.set_lending(spare, Box::new(to)),
            Self::VaH265(d) => d.set_lending(spare, Box::new(to)),
            Self::VaVp9(d) => d.set_lending(spare, Box::new(to)),
            Self::VaMpeg2(d) => d.set_lending(spare, Box::new(to)),
            Self::Hosted(d) => return d.set_lending(spare, Box::new(to)),
            _ => return false,
        }
        true
    }

    /// Has NVDEC's decoders, their pictures not processed, leave them on the GPU, `of` a size, at `size`
    /// and `depth` where they're given, and hand them to `to`; each then reaches the sink without
    /// samples, right after. Whether it does: the other decoders' don't.
    pub(crate) fn keep_on_nvidia(
        &mut self,
        (of, size, depth): ([u32; 2], Option<[u32; 2]>, Option<u8>),
        to: impl FnMut(pieria_nvenc::GpuPicture) + 'static,
    ) -> bool {
        let lending = Lending {
            of,
            size,
            depth,
            to: Box::new(to),
        };
        match self {
            Self::Nvdec(d) => d.set_lending(lending),
            Self::NvVc1(d) => d.set_lending(lending),
            Self::NvVp9(d) => d.set_lending(lending),
            Self::NvH264(d) => d.set_lending(lending),
            Self::NvH265(d) => d.set_lending(lending),
            Self::NvMpeg2(d) => d.set_lending(lending),
            Self::Hosted(d) => return d.inner_mut().keep_on_nvidia((of, size, depth), lending.to),
            _ => return false,
        }
        true
    }

    /// The GPU's time in the picture shader so far, where pictures are processed.
    pub(crate) fn shader_time(&self) -> Option<Duration> {
        match self {
            Self::H264(d) => d.shader_time(),
            Self::H265(d) => d.shader_time(),
            Self::Av1(d) => d.shader_time(),
            Self::Vp9(d) => d.shader_time(),
            Self::Hosted(d) => d.shader_time(),
            Self::VaH264(_)
            | Self::VaH265(_)
            | Self::VaVc1(_)
            | Self::VaVp9(_)
            | Self::VaMpeg2(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
            | Self::NvH264(_)
            | Self::NvH265(_)
            | Self::NvMpeg2(_)
            | Self::Cpu(_) => None,
        }
    }
}
