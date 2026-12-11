//! A decoder of any codec through any interface: Vulkan Video, VA-API or NVDEC.

use std::time::Duration;

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Format, Stats};
use pieria_gpu::picture::Process;
use pieria_gpu::{Av1Decoder, H264Decoder, HevcDecoder};
use pieria_nvenc::nvdec::Av1Decoder as NvdecAv1Decoder;

use pieria_gpu::picture::burn::Overlays;

use pieria_subs::styles::YcbcrMatrix;

use super::burn::{Burner, Script, Times, Timing, coding};
use super::run::{Backend, Stopped};
use super::{Sink, failure, nvdec, process, vaapi};
use crate::Failure;

/// A decoder of any codec, each a few kilobytes of state.
pub(crate) enum Decoder<'a> {
    H264(Box<H264Decoder<'a>>),
    H265(Box<HevcDecoder<'a>>),
    Av1(Box<Av1Decoder<'a>>),
    VaH264(Box<pieria_vaapi::H264Decoder<'a>>),
    VaH265(Box<pieria_vaapi::HevcDecoder<'a>>),
    Nvdec(Box<NvdecAv1Decoder>),
}

/// Calls the same method on any decoder.
macro_rules! either {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call,
            Decoder::H265($d) => $call,
            Decoder::Av1($d) => $call,
            Decoder::VaH264($d) => $call,
            Decoder::VaH265($d) => $call,
            Decoder::Nvdec($d) => $call,
        }
    };
}

impl Backend for Decoder<'_> {
    fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::H264(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.push(nal, sink).map_err(Stopped::vulkan_av1),
            Self::VaH264(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
        }
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::H264(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.finish(sink).map_err(Stopped::vulkan_av1),
            Self::VaH264(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
        }
    }
}

impl<'a> Decoder<'a> {
    /// The interface it decodes through, as the summary names it.
    pub(crate) fn api(&self) -> &'static str {
        match self {
            Self::H264(_) | Self::H265(_) | Self::Av1(_) => "vulkan",
            Self::VaH264(_) | Self::VaH265(_) => "vaapi",
            Self::Nvdec(_) => "nvdec",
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
    /// Has Vulkan Video's decoders process each picture as `p` says; the others refuse.
    fn set_process(&mut self, p: Process) -> Result<(), DecodeError> {
        match self {
            Self::H264(d) => d.set_process(Some(p)),
            Self::H265(d) => d.set_process(Some(p)),
            Self::Av1(d) => d.set_process(Some(p)),
            Self::VaH264(_) | Self::VaH265(_) | Self::Nvdec(_) => Err(DecodeError::Unsupported(
                "only Vulkan Video's decoders process pictures".to_owned(),
            )),
        }
    }
    /// Has Vulkan Video's decoders burn `overlays`' bitmaps into each picture; the others
    /// refuse.
    fn set_overlays(&mut self, overlays: Box<dyn Overlays + 'a>) -> Result<(), DecodeError> {
        match self {
            Self::H264(d) => d.set_overlays(Some(overlays)),
            Self::H265(d) => d.set_overlays(Some(overlays)),
            Self::Av1(d) => d.set_overlays(Some(overlays)),
            Self::VaH264(_) | Self::VaH265(_) | Self::Nvdec(_) => {
                return Err(DecodeError::Unsupported(
                    "only Vulkan Video's decoders burn subtitles in".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Tells Vulkan Video's decoders the number of the frame whose units come next, which the
    /// pictures they bring report; the others, which don't burn in, needn't know it.
    fn set_tag(&mut self, tag: Option<u64>) {
        match self {
            Self::H264(d) => d.set_tag(tag),
            Self::H265(d) => d.set_tag(tag),
            Self::Av1(d) => d.set_tag(tag),
            Self::VaH264(_) | Self::VaH265(_) | Self::Nvdec(_) => {}
        }
    }

    /// The GPU's time in the picture shader so far, where pictures are processed.
    pub(crate) fn shader_time(&self) -> Option<Duration> {
        match self {
            Self::H264(d) => d.shader_time(),
            Self::H265(d) => d.shader_time(),
            Self::Av1(d) => d.shader_time(),
            Self::VaH264(_) | Self::VaH265(_) | Self::Nvdec(_) => None,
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
    /// The subtitles to burn in, until the decoder has them.
    script: Option<&'d Script>,
    /// What their script's `YCbCr Matrix` says, for every processing given.
    ycbcr: Option<YcbcrMatrix>,
    /// The input's own times: IVF's, or a Matroska or MP4 file's.
    times: Option<Times>,
}

impl<'d, 'g> Following<'d, 'g> {
    pub(crate) fn new(
        decoder: &'d mut Decoder<'g>,
        wanted: &'d process::Wanted,
        codec: Codec,
        script: Option<&'d Script>,
        times: Option<Times>,
    ) -> Self {
        Self {
            decoder,
            wanted,
            codec,
            stream: process::Stream::default(),
            script,
            ycbcr: script.map(|s| s.ycbcr),
            times,
        }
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
        if self.wanted.any() {
            self.stream.see(self.codec, unit, &Limits::default());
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
        if let Some(Times::Container(presented)) = &self.times {
            self.decoder.set_tag(presented.borrow().current());
        }
        self.decoder.push(unit, sink)
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.decoder.finish(sink)
    }
}
