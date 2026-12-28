//! VP9 on the processor ([`Vp9`]): `pieria-vp9` put behind the interface of the GPU decoders,
//! with the frames, counts and refusals of the GPU path (docs/decisions/vp9-cpu-path.md).

use std::io;

use pieria_core::Error;
use pieria_gpu::decode::{Format, Stats, vp9_format};
use pieria_headers::vp9::{self, Frame, Stream};
use pieria_vp9::{DecodeError, Decoder};

use super::{frame, stopped, unwritten};
use crate::gpu_decode::Sink;
use crate::gpu_decode::run::Stopped;

/// Pieria's VP9 decoder on the processor, handing on frames as the GPU path does: each at its
/// own size, all of the first one's bit depth, which is 8 or 10.
pub(crate) struct Vp9<'a> {
    decoder: &'a mut Decoder,
    /// Reads the chunks beside the decoder up to the first frame it decodes, for `format`.
    headers: Stream,
    /// The first frame's format, once its chunk is taken.
    format: Option<Format>,
}

impl<'a> Vp9<'a> {
    /// Wraps `decoder`, at the start of a stream.
    pub(super) fn new(decoder: &'a mut Decoder) -> Self {
        let mut headers = Stream::new();
        // As the decoder starts.
        headers.start_at_intra_only();
        Self {
            decoder,
            headers,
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

    /// Takes the next chunk, a frame or a superframe, handing the frames it shows to `sink`.
    pub(super) fn push(&mut self, chunk: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        if self.format.is_none() {
            self.format = self.first(chunk);
            // P010 holds 10 bits, and no job here takes more.
            if self.format.is_some_and(|f| f.bit_depth > 10) {
                return Err(stopped(Error::Unsupported {
                    at: 0,
                    what: "VP9 of 12 bits a sample (8 and 10 are decoded)",
                }));
            }
        }
        self.run(sink, |d, out| d.push(chunk, out))
    }

    /// Ends the stream, handing on the frames left.
    pub(super) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        self.run(sink, |d, out| d.finish(out))
    }

    /// The format of the first frame `chunk` decodes, if it does. What can't be read the decoder
    /// drops or refuses.
    fn first(&mut self, chunk: &[u8]) -> Option<Format> {
        let Ok(frames) = vp9::frames(chunk) else {
            self.headers.lose();
            return None;
        };
        frames
            .into_iter()
            .find_map(|data| match self.headers.frame(data) {
                Ok(Some(Frame::Decode { header, .. })) => Some(vp9_format(&header)),
                _ => None,
            })
    }

    /// Has the decoder take `step`, the frames it hands on going to `sink`. A frame of another
    /// bit depth than the first is refused, as a GPU session refuses it: the summary and the
    /// frames' layout are the first one's.
    fn run(
        &mut self,
        sink: &mut Sink<'_>,
        step: impl FnOnce(&mut Decoder, &mut pieria_vp9::Sink<'_>) -> Result<(), DecodeError>,
    ) -> Result<(), Stopped> {
        let depth = self.format.map(|f| f.bit_depth);
        let mut changed = false;
        let ran = step(self.decoder, &mut |f| {
            if depth.is_some_and(|d| d != f.bit_depth) {
                changed = true;
                return Err(io::ErrorKind::Unsupported.into());
            }
            sink(&frame(f.size, f.data, f.order, f.tag))
        });
        if changed {
            return Err(stopped(Error::Unsupported {
                at: 0,
                what: "a VP9 stream whose bit depth changes",
            }));
        }
        ran.map_err(Stopped::from)
    }

    /// The first frame's format, once its chunk is taken.
    pub(super) fn format(&self) -> Option<Format> {
        self.format
    }

    /// What the stream held besides its frames. The frames dropped and passed over are those of
    /// the chunks pushed so far, as the GPU decoders count them, however many frames before them
    /// the threads still have: `stills` takes their times out by it.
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

impl From<DecodeError> for Stopped {
    fn from(e: DecodeError) -> Self {
        match e {
            DecodeError::Stream(e) => stopped(e),
            DecodeError::Write(kind) => unwritten(kind),
        }
    }
}
