//! MPEG-2 on the processor ([`Mpeg2`]): `pieria-mpeg2` put behind the interface of the GPU
//! decoders for `pieria transcode`, its planar frames handed on as NV12
//! (docs/decisions/mpeg2-decoder.md).

use std::io;

use pieria_core::{Error, Limits};
use pieria_gpu::decode::{Codec, Format, Stats};
use pieria_mpeg2::{ChromaFormat, Decoder, Picture};

use super::fields::{Fields, first};
use super::{frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::run::Stopped;

/// Why a 4:2:2 stream isn't taken: the encoders and the picture shader take 4:2:0.
pub(crate) const NOT_420: &str = "MPEG-2 video in other than 4:2:0";

/// Pieria's MPEG-2 decoder, handing on each frame once, whatever `repeat_first_field` says: its
/// time in the file is what it's shown by.
pub(crate) struct Mpeg2<'a> {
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
}

impl<'a> Mpeg2<'a> {
    /// Wraps `decoder`, at the start of a stream.
    pub(super) fn new(decoder: &'a mut Decoder) -> Self {
        Self {
            decoder,
            out: Out::default(),
        }
    }

    /// Takes the stream's next bytes, a frame of the file's, handing frames to `sink`.
    pub(super) fn push(
        &mut self,
        data: &[u8],
        limits: &Limits,
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        self.run(limits, sink, |d, out| d.push(data, out))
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
    /// predicts from, or for a `broken_link`.
    pub(super) fn stats(&self) -> Stats {
        let s = self.decoder.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: s.damaged_slices,
            dropped_pictures: 0,
            skipped_pictures: s.skipped + s.broken_link,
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

impl Out {
    fn picture(&mut self, p: &Picture<'_>, limits: &Limits, sink: &mut Sink<'_>) {
        if self.stopped.is_some() {
            return;
        }
        if let Err(e) = self.nv12(p, limits) {
            self.stopped = Some(stopped(e));
            return;
        }
        let size = [p.sequence.width, p.sequence.height];
        self.format.get_or_insert_with(|| format(p));
        self.fields.set(first(
            !p.sequence.progressive && !p.progressive_frame,
            p.top_field_first,
        ));
        let handed = sink(&frame(size, &self.nv12, self.shown, p.tag));
        self.shown = self.shown.saturating_add(1);
        self.stopped = handed.err().map(|e: io::Error| unwritten(e.kind()));
    }

    /// Lays `p` out as NV12 in `self.nv12`: the luma, then Cb and Cr in turn.
    fn nv12(&mut self, p: &Picture<'_>, limits: &Limits) -> Result<(), Error> {
        if p.sequence.chroma != ChromaFormat::Yuv420 {
            return Err(Error::Unsupported {
                at: 0,
                what: NOT_420,
            });
        }
        let ((w, h), (cw, ch)) = (p.size(0), p.size(1));
        let bytes = w.saturating_mul(h) + 2 * cw.saturating_mul(ch);
        self.nv12.clear();
        self.nv12.reserve(limits.allocation(bytes as u64, 0)?);
        interleave(&mut self.nv12, p.lines(0), p.lines(1).zip(p.lines(2)));
        Ok(())
    }
}

/// Puts a frame's lines after `nv12`: the luma's, then Cb's and Cr's, their samples in turn.
pub(super) fn interleave<'p>(
    nv12: &mut Vec<u8>,
    luma: impl Iterator<Item = &'p [u8]>,
    chroma: impl Iterator<Item = (&'p [u8], &'p [u8])>,
) {
    for line in luma {
        nv12.extend_from_slice(line);
    }
    for (cb, cr) in chroma {
        let start = nv12.len();
        nv12.resize(start + 2 * cb.len(), 0);
        let pairs = nv12
            .get_mut(start..)
            .unwrap_or_default()
            .as_chunks_mut::<2>();
        for ((pair, &b), &r) in pairs.0.iter_mut().zip(cb).zip(cr) {
            *pair = [b, r];
        }
    }
}

/// The stream's format, from its first frame.
fn format(p: &Picture<'_>) -> Format {
    let s = p.sequence;
    Format {
        codec: Codec::Mpeg2,
        // The profile's and the level's own bits of `profile_and_level_indication`.
        profile_idc: (s.profile_and_level >> 4) & 7,
        level_idc: s.profile_and_level & 15,
        bit_depth: 8,
        coded_extent: [s.coded_width(), s.coded_height()],
        crop: [0, 0, s.width, s.height],
        interlaced: !s.progressive,
        slots: 3,
        references: 2,
    }
}
