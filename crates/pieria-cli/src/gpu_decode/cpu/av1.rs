//! AV1 on the processor ([`Av1`]): `pieria-av1dec` put behind the interface of the GPU decoders,
//! with the frames, counts and refusals of the GPU path (docs/decisions/av1-cpu-path.md).

use std::io;

use pieria_av1dec::{DecodeError, Decoder};
use pieria_core::{Error, Limits};
use pieria_gpu::decode::{Format, Stats, av1_format};
use pieria_headers::av1::Stream;

use super::{frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::run::Stopped;

/// Pieria's AV1 decoder on the processor, handing on frames as the GPU path does: as decoded,
/// those whose film grain is left out counted, all of the first one's bit depth.
pub(crate) struct Av1<'a> {
    decoder: &'a mut Decoder,
    /// Reads the units beside the decoder up to the first frame it decodes, for `format`.
    headers: Stream,
    /// The first frame's format, once its unit is taken.
    format: Option<Format>,
    grain_left_out: u64,
}

impl<'a> Av1<'a> {
    /// Wraps `decoder`, at the start of a stream.
    pub(super) fn new(decoder: &'a mut Decoder) -> Self {
        decoder.set_film_grain(false);
        let mut headers = Stream::new();
        // As the decoder takes them.
        headers.larger_frames = true;
        Self {
            decoder,
            headers,
            format: None,
            grain_left_out: 0,
        }
    }

    /// Takes the next temporal unit, handing the frame it shows to `sink`.
    pub(super) fn push(
        &mut self,
        unit: &[u8],
        limits: &Limits,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        if self.format.is_none() {
            self.format = self.first(unit, limits);
        }
        self.run(sink, |d, out| d.push(unit, out))
    }

    /// Ends the stream, handing on the frames left.
    pub(super) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.run(sink, |d, out| d.finish(out))
    }

    /// The format of the first frame `unit` decodes, if it does. What can't be read the decoder
    /// drops or refuses.
    fn first(&mut self, unit: &[u8], limits: &Limits) -> Option<Format> {
        let frames = self.headers.temporal_unit(unit, limits).ok()?;
        let first = frames.iter().find(|f| f.decode.is_some())?;
        Some(av1_format(self.headers.sequence()?, &first.header))
    }

    /// Has the decoder take `step`, the frames it hands on going to `sink`. A frame of another
    /// bit depth than the first is refused, as a GPU session refuses it: the summary and the
    /// frames' layout are the first one's.
    fn run(
        &mut self,
        sink: &mut Sink<'_>,
        step: impl FnOnce(&mut Decoder, &mut pieria_av1dec::Sink<'_>) -> Result<(), DecodeError>,
    ) -> Result<(), Stopped> {
        let depth = self.format.map(|f| f.bit_depth);
        let (mut changed, grain_left_out) = (false, &mut self.grain_left_out);
        let ran = step(self.decoder, &mut |f| {
            if depth.is_some_and(|d| d != f.bit_depth) {
                changed = true;
                return Err(io::ErrorKind::Unsupported.into());
            }
            *grain_left_out += u64::from(f.grain_left_out);
            sink(&frame(f.size, f.data, f.order, f.tag))
        });
        if changed {
            return Err(stopped(Error::Unsupported {
                at: 0,
                what: "an AV1 stream whose bit depth changes",
            }));
        }
        ran.map_err(Stopped::from)
    }

    /// The first frame's format, once its unit is taken.
    pub(super) fn format(&self) -> Option<Format> {
        self.format
    }

    /// What the stream held besides its frames. The units dropped and frames passed over are
    /// those of the units pushed so far, as the GPU decoders count them, however many frames
    /// before them the threads still have: `stills` takes their times out by it.
    pub(super) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: 0,
            dropped_pictures: self.decoder.units_dropped(),
            skipped_pictures: self.decoder.frames_skipped(),
            missing_references: s.missing_references,
            redundant_slices: 0,
            grain_left_out: self.grain_left_out,
        }
    }

    /// Has frames written only where `wanted` says so (`pieria_av1dec::Decoder::set_wanted`).
    pub(super) fn set_wanted(&mut self, wanted: Box<dyn FnMut() -> bool>) {
        self.decoder.set_wanted(Some(wanted));
    }

    /// Tags the units that follow.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        self.decoder.set_tag(tag);
    }
}

impl From<DecodeError> for Stopped {
    fn from(e: DecodeError) -> Self {
        match e {
            DecodeError::Stream(e) => stopped(e),
            DecodeError::Write(kind) => unwritten(kind),
        }
    }
}
