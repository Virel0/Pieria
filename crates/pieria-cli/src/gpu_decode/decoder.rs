//! A decoder of any codec through any interface: Vulkan Video, VA-API, NVDEC, or H.264,
//! H.265 and AV1 on the processor.

use std::time::Duration;

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Format, Stats};
use pieria_gpu::picture::Process;
use pieria_gpu::{Av1Decoder, H264Decoder, HevcDecoder, Vp9Decoder};
use pieria_nvenc::nvdec::{
    Av1Decoder as NvdecAv1Decoder, Vc1Decoder as NvdecVc1Decoder, Vp9Decoder as NvdecVp9Decoder,
};

use pieria_gpu::picture::burn::Overlays;

use pieria_subs::styles::YcbcrMatrix;

use super::burn::{Burner, Script, Times, Timing, coding};
use super::cpu::CpuDecoder;
use super::hosted::Hosted;
use super::run::{Backend, Stopped};
use super::{Sink, failure, nvdec, process, vaapi};
use crate::Failure;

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
            Self::Nvdec(_) | Self::NvVc1(_) | Self::NvVp9(_) => "nvdec",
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
            | Self::Hosted(_)
            | Self::Cpu(_) => None,
        }
    }
    /// Has Vulkan Video's decoders process each picture as `p` says, and the pictures of a decoder
    /// that hands them on in host memory processed on their way out ([`Hosted`]); VA-API's H.264,
    /// H.265 and MPEG-2 decoders change size and bit depth ([`vaapi::process`]); the others refuse.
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
            Self::VaMpeg2(d) => vaapi::process(&p)
                .map(|p| d.set_process(p))
                .ok_or_else(more),
            Self::VaVc1(_)
            | Self::VaVp9(_)
            | Self::Nvdec(_)
            | Self::NvVc1(_)
            | Self::NvVp9(_)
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
            | Self::Cpu(_) => {
                return Err(DecodeError::Unsupported(
                    "only Vulkan Video's decoders and NVDEC's burn subtitles in".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Has Vulkan Video's H.265 decoder turn each picture from Dolby Vision profile 5 into
    /// HDR10 with the RPU `reshaping` gives; the others refuse.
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
            _ => Err(DecodeError::Unsupported(
                "Dolby Vision profile 5 needs H.265 through Vulkan Video".to_owned(),
            )),
        }
    }

    /// Tells the decoder the number of the frame whose units come next, which the pictures they
    /// bring report: every decoder takes it, as `pieria transcode` times each one's pictures
    /// by it.
    fn set_tag(&mut self, tag: Option<u64>) {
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
            Self::Nvdec(d) => d.set_tag(tag),
            Self::Hosted(d) => d.inner_mut().set_tag(tag),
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

    /// Has VA-API's decoders read out only the pictures `wanted` asks for, as it's asked just
    /// before each; the others read out every picture, the processor's having them in memory.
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
            | Self::Cpu(_) => {}
            Self::Hosted(d) => d.inner_mut().set_wanted(wanted),
        }
    }

    /// Has VA-API's H.264, H.265 and MPEG-2 decoders lend their pictures to `to` on the GPU rather than
    /// read them out, where it may hold `spare` at once; each then reaches the sink without
    /// samples, right after. Whether it does: the other decoders' pictures come in host memory.
    pub(crate) fn set_lending(
        &mut self,
        spare: usize,
        to: impl FnMut(pieria_vaapi::Picture) + 'static,
    ) -> bool {
        match self {
            Self::VaH264(d) => d.set_lending(spare, Box::new(to)),
            Self::VaH265(d) => d.set_lending(spare, Box::new(to)),
            Self::VaMpeg2(d) => d.set_lending(spare, Box::new(to)),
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
            | Self::Cpu(_) => None,
        }
    }
}

/// A decoder that takes in what each unit says of the stream before decoding it and, with
/// processing wanted, has its pictures processed as that comes to.
pub(crate) struct Following<'d, 'g> {
    decoder: &'d mut Decoder<'g>,
    wanted: &'d process::Wanted,
    codec: Codec,
    stream: process::Stream,
    /// For VP9, what reads its colour from its frames for `stream`.
    vp9: Option<process::Vp9Colour>,
    /// The subtitles to burn in, until the decoder has them.
    script: Option<&'d Script>,
    /// What their script's `YCbCr Matrix` says, for every processing given.
    ycbcr: Option<YcbcrMatrix>,
    /// The input's own times: IVF's, or a Matroska or MP4 file's.
    times: Option<Times>,
    /// Dolby Vision profile 5's RPUs, and whether the decoder has been given them.
    #[cfg(feature = "dolby-vision-5")]
    rpu: Option<(super::dovi::Rpu, bool)>,
}

impl<'d, 'g> Following<'d, 'g> {
    /// Feeds `decoder`; `container` is what it is told beside the stream
    /// ([`process::Container`]): VC-1's colour, which the probe reads from its sequence header,
    /// and VP9's container's own colour description and the light tone mapping takes, which VP9
    /// has nowhere else.
    pub(crate) fn new(
        decoder: &'d mut Decoder<'g>,
        wanted: &'d process::Wanted,
        codec: Codec,
        script: Option<&'d Script>,
        times: Option<Times>,
        container: &process::Container,
    ) -> Self {
        Self {
            decoder,
            wanted,
            codec,
            stream: container.stream(codec),
            vp9: (codec == Codec::Vp9).then(|| process::Vp9Colour::new(container.colour.as_ref())),
            script,
            ycbcr: script.map(|s| s.ycbcr),
            times,
            #[cfg(feature = "dolby-vision-5")]
            rpu: wanted
                .dolby_vision
                .then(|| (super::dovi::Rpu::new(), false)),
        }
    }
}

impl<'g> Following<'_, 'g> {
    /// The decoder it feeds.
    pub(crate) fn decoder(&self) -> &Decoder<'g> {
        self.decoder
    }
}

impl Following<'_, '_> {
    /// Where the pictures' times come from: a Matroska or MP4 file's timestamps, else the
    /// stream's frame rate, else IVF's timestamps; refused with exit status 4 where there's
    /// none.
    fn timing(&self) -> Result<Timing, Failure> {
        if let Some(Times::Container(presented)) = &self.times {
            return Ok(Timing::Presented(presented.clone()));
        }
        if let Some(frame) = self.stream.frame.filter(|&(n, d)| n > 0 && d > 0) {
            return Ok(Timing::Rate(frame));
        }
        match &self.times {
            Some(Times::Ivf(stamps))
                if stamps.borrow().tick.0 > 0 && stamps.borrow().tick.1 > 0 =>
            {
                Ok(Timing::Stamps(stamps.clone()))
            }
            _ => Err(Failure::new(
                4,
                "--subtitles needs a stream whose headers give its frame rate, or IVF's timestamps",
            )),
        }
    }
}

impl Backend for Following<'_, '_> {
    fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        #[cfg(feature = "dolby-vision-5")]
        if let Some(seen) = self.see_rpu(unit)? {
            if !seen {
                return Ok(());
            }
            return self.push_unit(unit, sink);
        }
        self.push_unit(unit, sink)
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.decoder.finish(sink)
    }
}

impl Following<'_, '_> {
    /// Takes in `unit` as [`Backend::push`] does, once Dolby Vision's RPUs have had their look.
    fn push_unit(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        if self.wanted.any() {
            match self.vp9.as_mut() {
                Some(vp9) => vp9.see(unit, &mut self.stream),
                None => self.stream.see(self.codec, unit, &Limits::default()),
            }
            if let Some(mut p) = self.stream.process(self.wanted)? {
                if let (Some(ycbcr), Some(own)) = (self.ycbcr, p.burn_in) {
                    p.burn_in = Some(coding(ycbcr, own));
                }
                self.decoder.set_process(p).map_err(failure)?;
                if let Some(script) = self.script.take() {
                    let burner = Burner::new(script.clone(), self.timing()?);
                    self.decoder
                        .set_overlays(Box::new(burner))
                        .map_err(failure)?;
                }
            }
        }
        #[cfg(feature = "dolby-vision-5")]
        let tagged = self.rpu.is_some();
        #[cfg(not(feature = "dolby-vision-5"))]
        let tagged = false;
        if let (false, Some(Times::Container(presented))) = (tagged, &self.times) {
            self.decoder.set_tag(presented.borrow().current());
        }
        self.decoder.push(unit, sink)
    }

    /// With `--dolby-vision 5`: reads `unit` if it is an RPU, tags the decoder's units with
    /// their access unit, takes the first RPU's mastering display as the stream's light where
    /// it gives none, and gives the decoder its RPUs from the first unit on, so it hears of the
    /// pictures skipped before the first sequence (no picture comes out before processing is
    /// set, in the push that brings the sequence). Whether the decoder should see `unit`; `None`
    /// without `--dolby-vision 5`.
    #[cfg(feature = "dolby-vision-5")]
    fn see_rpu(&mut self, unit: &[u8]) -> Result<Option<bool>, Stopped> {
        let file_tag = match &self.times {
            Some(Times::Container(presented)) => presented.borrow().current(),
            _ => None,
        };
        let Some((rpu, given)) = self.rpu.as_mut() else {
            return Ok(None);
        };
        let (tag, seen) = rpu.see(unit, file_tag)?;
        self.decoder.set_tag(tag);
        if let Some(m) = rpu
            .mastering
            .filter(|_| self.stream.light.mastering_peak.is_none())
        {
            self.stream.light.mastering_peak = Some(m.peak);
            self.stream.light.mastering_black = Some(m.black);
        }
        if !*given {
            self.decoder
                .set_reshaping(rpu.reshaping())
                .map_err(failure)?;
            *given = true;
        }
        Ok(Some(seen))
    }
}
