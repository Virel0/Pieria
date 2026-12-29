//! VP8 on the processor ([`Vp8`]): `pieria-vp8` put behind the interface of the GPU decoders
//! (docs/decisions/vp8-decoder.md).

use pieria_gpu::decode::{Codec, Format, Stats};
use pieria_vp8::{DecodeError, Decoder};

use super::{Engine, frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::run::Stopped;

/// Pieria's VP8 decoder, handing on each frame at its own size.
pub(crate) struct Vp8<'a> {
    decoder: &'a mut Decoder,
    /// The first frame's format, once it's out.
    format: Option<Format>,
}

impl<'a> From<&'a mut Decoder> for Engine<'a> {
    fn from(decoder: &'a mut Decoder) -> Self {
        Self::Vp8(Vp8::new(decoder))
    }
}

impl<'a> Vp8<'a> {
    /// Wraps `decoder`, at the start of a stream.
    pub(super) fn new(decoder: &'a mut Decoder) -> Self {
        Self {
            decoder,
            format: None,
        }
    }

    /// Asks `wanted` before each frame whether its samples are.
    pub(super) fn set_wanted(&mut self, wanted: impl FnMut() -> bool + 'static) {
        self.decoder.set_wanted(wanted);
    }

    /// Decodes the luma plane alone, from the stream's start.
    pub(super) fn set_luma_only(&mut self) {
        self.decoder.set_luma_only(true);
    }

    /// Takes the next chunk, a frame, handing the frames shown to `sink`.
    pub(super) fn push(&mut self, chunk: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.run(sink, |d, out| d.push(chunk, out))
    }

    /// Ends the stream, handing on the frames left.
    pub(super) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.run(sink, |d, out| d.finish(out))
    }

    /// Has the decoder take `step`, the frames it hands on going to `sink`.
    fn run(
        &mut self,
        sink: &mut Sink<'_>,
        step: impl FnOnce(&mut Decoder, &mut pieria_vp8::Sink<'_>) -> Result<(), DecodeError>,
    ) -> Result<(), Stopped> {
        let first = &mut self.format;
        let ran = step(self.decoder, &mut |f| {
            first.get_or_insert_with(|| format(f.size));
            sink(&frame(f.size, f.data, f.order, f.tag))
        });
        ran.map_err(Stopped::from)
    }

    /// The first frame's format, once it's out.
    pub(super) fn format(&self) -> Option<Format> {
        self.format
    }

    /// What the stream held besides its frames, as VP9's decoder counts it.
    pub(super) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: 0,
            dropped_pictures: s.dropped_frames,
            skipped_pictures: s.skipped_frames,
            missing_references: s.missing_references,
            redundant_slices: 0,
            grain_left_out: 0,
        }
    }

    /// Tags the chunks that follow.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        self.decoder.set_tag(tag);
    }
}

/// The stream's format, from its first frame: VP8 has no profile that decides anything here, and no
/// levels.
fn format([width, height]: [u32; 2]) -> Format {
    Format {
        codec: Codec::Vp8,
        profile_idc: 0,
        level_idc: 0,
        bit_depth: 8,
        coded_extent: [width.next_multiple_of(16), height.next_multiple_of(16)],
        crop: [0, 0, width, height],
        interlaced: false,
        slots: 4,
        references: 3,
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
