//! What a stream says of itself as its units go to a decoder, and the processing and tags the
//! decoder is given for it: each picture is processed as its own sequence asks, also where it comes
//! out after the next one has begun ([`pieria_gpu::picture::Processes`]).

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_gpu::picture::Process;
use pieria_subs::styles::YcbcrMatrix;

use super::Decoder;
use crate::Failure;
use crate::gpu_decode::burn::{Burner, Script, Times, Timing, coding};
use crate::gpu_decode::cpu::held::HeldSink;
#[cfg(feature = "dolby-vision-5")]
use crate::gpu_decode::dovi;
use crate::gpu_decode::run::{Backend, Stopped};
use crate::gpu_decode::{Sink, failure, process};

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
    /// The processing given last, and how often it has changed, which tags the units of a stream
    /// whose frames aren't numbered.
    given: (Option<Process>, u64),
    /// Dolby Vision profile 5's RPUs, and whether the decoder has been given them.
    #[cfg(feature = "dolby-vision-5")]
    rpu: Option<(dovi::Rpu, bool)>,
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
            given: (None, 0),
            #[cfg(feature = "dolby-vision-5")]
            rpu: wanted.dolby_vision.then(|| (dovi::Rpu::new(), false)),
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
        if self.see_rpu(unit)? == Some(false) {
            return Ok(());
        }
        self.take_in(unit)?;
        self.decoder.push(unit, sink)
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.decoder.finish(sink)
    }
    fn push_held(&mut self, unit: &[u8], sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        #[cfg(feature = "dolby-vision-5")]
        if self.see_rpu(unit)? == Some(false) {
            return Ok(());
        }
        self.take_in(unit)?;
        self.decoder.push_held(unit, sink)
    }
    fn finish_held(&mut self, sink: &mut HeldSink<'_>) -> Result<(), Stopped> {
        self.decoder.finish_held(sink)
    }
}

impl Following<'_, '_> {
    /// Takes in what `unit` says of the stream, and tells the decoder what it needs of that before
    /// it takes `unit` itself, once Dolby Vision's RPUs have had their look.
    fn take_in(&mut self, unit: &[u8]) -> Result<(), Stopped> {
        if self.wanted.any() {
            match self.vp9.as_mut() {
                Some(vp9) => vp9.see(unit, &mut self.stream),
                None => self.stream.see(self.codec, unit, &Limits::default()),
            }
        }
        // An access unit's tag is new at its first slice, where Dolby Vision's RPUs are read by it.
        #[cfg(feature = "dolby-vision-5")]
        let (tagged, begins) = self
            .rpu
            .as_ref()
            .map_or((false, true), |(rpu, _)| (true, rpu.begins));
        #[cfg(not(feature = "dolby-vision-5"))]
        let (tagged, begins) = (false, true);
        if let (false, Some(Times::Container(presented))) = (tagged, &self.times) {
            self.decoder.set_tag(presented.borrow().current());
        }
        if begins {
            self.settle(tagged)?;
        }
        Ok(())
    }

    /// Gives the decoder the processing of the units tagged as now, and of those after them,
    /// as the stream has said so far; `tagged` where the units have tags of their own.
    fn settle(&mut self, tagged: bool) -> Result<(), Stopped> {
        let stream = self.stream;
        #[cfg(feature = "dolby-vision-5")]
        let stream = match &self.rpu {
            Some((rpu, _)) => rpu.lit(stream),
            None => stream,
        };
        let Some(mut p) = stream.process(self.wanted)? else {
            return Ok(());
        };
        if let (Some(ycbcr), Some(own)) = (self.ycbcr, p.burn_in) {
            p.burn_in = Some(coding(ycbcr, own));
        }
        if self.given.0 != Some(p) {
            self.given = (Some(p), self.given.1 + 1);
            if !tagged && !matches!(self.times, Some(Times::Container(_))) {
                self.decoder.set_tag(Some(self.given.1));
            }
        }
        self.decoder.set_process(p).map_err(failure)?;
        if let Some(script) = self.script.take() {
            let burner = Burner::new(script.clone(), self.timing()?);
            self.decoder
                .set_overlays(Box::new(burner))
                .map_err(failure)?;
        }
        Ok(())
    }

    /// With `--dolby-vision 5`: reads `unit` if it is an RPU, tags the decoder's units with
    /// their access unit, takes each sequence's first RPU's mastering display as its light where
    /// it gives none ([`dovi::Rpu::lit`]), and gives the decoder its RPUs from the first
    /// unit on, so it hears of the pictures skipped before the first sequence (no picture comes
    /// out before processing is set, at the first slice). Whether the decoder should see `unit`;
    /// `None` without `--dolby-vision 5`.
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
        if !*given {
            self.decoder
                .set_reshaping(rpu.reshaping())
                .map_err(failure)?;
            if !self.decoder.tells_unshown() {
                rpu.untold();
            }
            *given = true;
        }
        if !seen {
            // An RPU's light is its own picture's too.
            self.settle(true)?;
        }
        Ok(Some(seen))
    }
}

#[cfg(test)]
mod tests;
