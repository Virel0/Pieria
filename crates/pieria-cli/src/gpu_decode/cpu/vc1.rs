//! VC-1 on the processor ([`Vc1`]): `pieria-vc1` put behind the interface of the GPU decoders,
//! its planar frames handed on as NV12 (docs/decisions/vc1-cpu-decoder.md).

use std::io;

use pieria_core::{Error, Limits};
use pieria_gpu::decode::{Codec, Format, Stats};
use pieria_vc1::{Decoder, FrameCoding, Picture};

use super::fields::{Fields, first};
use super::mpeg2::interleave;
use super::{frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::run::Stopped;

/// Pieria's VC-1 decoder, handing on each frame once, whatever its repeat flags say: its time
/// in the file is what it's shown by.
pub(crate) struct Vc1<'a> {
    decoder: &'a mut Decoder,
    out: Out,
}

/// The frames on their way out.
#[derive(Default)]
struct Out {
    /// Asked before each frame whether its samples are wanted; without it all are.
    wanted: Option<Box<dyn FnMut() -> bool>>,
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
}

impl<'a> Vc1<'a> {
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

    /// Decodes the luma plane alone, from the stream's start.
    pub(super) fn set_luma_only(&mut self) {
        self.decoder.set_luma_only(true);
    }

    /// Takes the stream's next unit: an Advanced profile BDU after its start code, or annex
    /// L's sequence layer and then a frame as stored; frames go to `sink`.
    pub(super) fn push(
        &mut self,
        unit: &[u8],
        limits: &Limits,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        self.run(limits, sink, |d, out| d.push(unit, out))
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

    /// What the stream held besides its frames.
    pub(super) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: s.damaged_slices,
            dropped_pictures: s.dropped,
            skipped_pictures: s.skipped,
            missing_references: 0,
            redundant_slices: 0,
            grain_left_out: 0,
        }
    }

    /// Says in `fields`, before each frame, which of its fields is shown first.
    pub(super) fn set_fields(&mut self, fields: Fields) {
        self.out.fields = fields;
    }

    /// Tags the units that follow.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        self.decoder.set_tag(tag);
    }
}

impl Out {
    fn picture(&mut self, p: &Picture<'_>, limits: &Limits, sink: &mut Sink<'_>) {
        if self.stopped.is_some() {
            return;
        }
        self.nv12.clear();
        // A frame no one wants goes on without its samples.
        if self.wanted.as_mut().is_none_or(|wanted| wanted()) {
            let ((w, h), (cw, ch)) = (p.plane_size(0), p.plane_size(1));
            let bytes = w.saturating_mul(h) + 2 * cw.saturating_mul(ch);
            match limits.allocation(bytes as u64, 0) {
                Ok(bytes) => self.nv12.reserve(bytes),
                Err(e) => {
                    self.stopped = Some(stopped(e));
                    return;
                }
            }
            interleave(&mut self.nv12, p.lines(0), p.lines(1).zip(p.lines(2)));
        }
        self.format.get_or_insert_with(|| format(p));
        let size = [p.size.0, p.size.1];
        self.fields.set(first(
            p.coding != FrameCoding::Progressive,
            p.top_field_first,
        ));
        let handed = sink(&frame(size, &self.nv12, self.shown, p.tag));
        self.shown = self.shown.saturating_add(1);
        self.stopped = handed.err().map(|e: io::Error| unwritten(e.kind()));
    }
}

/// The stream's format, from its first frame.
fn format(p: &Picture<'_>) -> Format {
    let s = p.stream;
    Format {
        codec: Codec::Vc1,
        profile_idc: s.profile.number(),
        level_idc: s.level,
        bit_depth: 8,
        coded_extent: [s.max_size.0, s.max_size.1].map(|side| side.next_multiple_of(16)),
        crop: [0, 0, p.size.0, p.size.1],
        interlaced: s.interlaced,
        slots: 3,
        references: 2,
    }
}
