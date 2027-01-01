//! MPEG-4 Part 2 on the processor ([`Mpeg4`]): `pieria-mpeg4` put behind the interface of the GPU
//! decoders, its planar frames handed on as NV12 (docs/decisions/mpeg4-part2-decoder.md).

use std::io;
use std::rc::Rc;

use pieria_core::{Error, Limits};
use pieria_gpu::decode::{Codec, Format, Stats};
use pieria_h264enc::Chroma;
use pieria_mpeg4::{Decoder, Picture, Sequence};

use super::fields::{Fields, first};
use super::mpeg2::interleave;
use super::{CpuDecoder, Engine, frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::hosted::{Buffers, hand_on};
use crate::gpu_decode::run::Stopped;

/// Pieria's MPEG-4 Part 2 decoder.
pub(crate) struct Mpeg4<'a> {
    decoder: &'a mut Decoder,
    out: Out,
}

/// The frames on their way out.
#[derive(Default)]
struct Out {
    /// The last frame, as NV12.
    nv12: Vec<u8>,
    /// The frames handed on, which numbers them.
    shown: i32,
    /// The first frame's format.
    format: Option<Format>,
    /// Why no more frames are handed on.
    stopped: Option<Stopped>,
    /// Where the field of a frame shown first is said.
    fields: Fields,
    /// Asked before each frame whether its samples are wanted.
    wanted: Option<Box<dyn FnMut() -> bool>>,
    /// Where `nv12` itself is handed over, if frames aren't to be copied from it.
    buffers: Option<Rc<Buffers>>,
}

impl<'a> Mpeg4<'a> {
    /// Wraps `decoder`, at the start of a stream.
    pub(super) fn new(decoder: &'a mut Decoder) -> Self {
        Self {
            decoder,
            out: Out::default(),
        }
    }

    /// Asks `wanted` before each frame whether its samples are.
    pub(super) fn set_wanted(&mut self, wanted: Box<dyn FnMut() -> bool>) {
        self.out.wanted = Some(wanted);
    }

    /// Takes the stream's next bytes, a frame of the file's, handing frames to `sink`.
    pub(super) fn push(
        &mut self,
        data: &[u8],
        limits: &Limits,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        self.run(limits, sink, |d, out| {
            d.push(data, out)?;
            d.end_of_frame(out)
        })
    }

    /// Ends the stream, handing on the frames left.
    pub(super) fn finish(&mut self, limits: &Limits, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.run(limits, sink, |d, out| d.finish(out))
    }

    /// Has the decoder take `step`, the frames it gives out going to `sink` until one can't.
    fn run(
        &mut self,
        limits: &Limits,
        sink: &mut Sink<'_>,
        step: impl FnOnce(&mut Decoder, &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error>,
    ) -> Result<(), Stopped> {
        let out = &mut self.out;
        let ran = step(self.decoder, &mut |p| out.picture(p, limits, sink));
        match out.stopped.take() {
            Some(stopped) => Err(stopped),
            None => ran.map_err(stopped),
        }
    }

    /// The first frame's format, once it's out.
    pub(super) fn format(&self) -> Option<Format> {
        self.out.format
    }

    /// What the stream held besides its frames: what was passed over for want of a frame it
    /// predicts from, or held no picture.
    pub(super) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: s.damaged,
            dropped_pictures: 0,
            skipped_pictures: s.skipped + s.empty,
            missing_references: 0,
            redundant_slices: 0,
            grain_left_out: 0,
        }
    }

    /// Says in `fields`, before each frame, which of its fields is shown first.
    pub(super) fn set_fields(&mut self, fields: Fields) {
        self.out.fields = fields;
    }

    /// Tags the bytes that follow.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        self.decoder.set_tag(tag);
    }
}

impl CpuDecoder<'_> {
    /// Has MPEG-4 Part 2's frames handed over through `buffers` rather than copied; the other codecs'
    /// are copied all the same.
    pub(crate) fn set_buffers(&mut self, buffers: Rc<Buffers>) {
        if let Engine::Mpeg4(d) = &mut self.engine {
            d.out.buffers = Some(buffers);
        }
    }
}

impl Out {
    fn picture(&mut self, p: &Picture<'_>, limits: &Limits, sink: &mut Sink<'_>) {
        if self.stopped.is_some() {
            return;
        }
        self.nv12.clear();
        if self.wanted.as_mut().is_none_or(|wanted| wanted())
            && let Err(e) = self.nv12(p, limits)
        {
            self.stopped = Some(stopped(e));
            return;
        }
        let size = [p.sequence.width, p.sequence.height];
        self.format.get_or_insert_with(|| format(p.sequence));
        self.fields
            .set(first(p.sequence.interlaced, p.top_field_first));
        let handed = hand_on(
            &frame(size, &[], self.shown, p.tag),
            (&mut self.nv12, Chroma::Pairs),
            (self.buffers.as_deref(), sink),
        );
        self.shown = self.shown.saturating_add(1);
        self.stopped = handed.err().map(|e: io::Error| unwritten(e.kind()));
    }

    /// Lays `p` out as NV12 in `self.nv12`: the luma, then Cb and Cr in turn.
    fn nv12(&mut self, p: &Picture<'_>, limits: &Limits) -> Result<(), Error> {
        let ((w, h), (cw, ch)) = (p.size(0), p.size(1));
        let bytes = w.saturating_mul(h) + 2 * cw.saturating_mul(ch);
        self.nv12.reserve(limits.allocation(bytes as u64, 0)?);
        interleave(&mut self.nv12, p.lines(0), p.lines(1).zip(p.lines(2)));
        Ok(())
    }
}

/// The stream's format, from its first frame. Its profile and level come before the headers the
/// decoder reads, and decide nothing here.
fn format(s: &Sequence) -> Format {
    Format {
        codec: Codec::Mpeg4,
        profile_idc: 0,
        level_idc: 0,
        bit_depth: 8,
        coded_extent: [s.coded_width(), s.coded_height()],
        crop: [0, 0, s.width, s.height],
        interlaced: s.interlaced,
        slots: 3,
        references: 2,
    }
}
