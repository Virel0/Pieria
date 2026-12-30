//! The decoder: a stream's chunks taken in order, each frame's header read and its decoding given to
//! a worker or done at once, the frames kept that later ones are predicted from, and those shown
//! handed on.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pieria_core::{Error, Limits};
use pieria_headers::vp8::FrameTag;

use crate::boolean::{Bits, BoolDecoder};
use crate::error::DecodeError;
use crate::frame::{self, Pool, Segments, Size};
use crate::header::{Header, State, Update};
use crate::job::Job;
use crate::output::{self, Frame, Stats};
use crate::threaded::Workers;

/// Where a decoded frame goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// Says whether the samples of the next frame handed on are wanted.
type Wanted = Box<dyn FnMut() -> bool>;

/// Whether frames can be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Position {
    /// No key frame came yet.
    Before,
    /// Every frame since the last key frame was read.
    Within,
    /// One wasn't: the frames up to the next key frame are dropped.
    Lost,
}

/// A VP8 stream being decoded on the processor. Give it each chunk in order, as a container holds its
/// samples (a frame each), with [`Decoder::push`]; the frames the stream shows go to the sink given,
/// in output order.
///
/// Decoding starts at a key frame: frames before the first are passed over. A frame that can't be
/// read is dropped with every frame after it up to the next key frame, and counted, as the frames
/// between would be predicted from it. An empty chunk, which a writer leaves for a frame its encoder
/// dropped, is nothing at all.
///
/// Once the sink fails, the decoder is finished: every later `push` gives the sink's error again and
/// does nothing.
pub struct Decoder {
    limits: Limits,
    position: Position,
    state: State,
    size: Size,
    /// The last, golden and altref frames.
    refs: [Option<Arc<frame::Frame>>; 3],
    /// The segments of the macroblocks, as the last frame that gave them did.
    segments: Arc<Segments>,
    /// The tag given for the chunks pushed now.
    tag: Option<u64>,
    shown: i32,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    out: Vec<u8>,
    stats: Stats,
    overrun: Arc<AtomicU64>,
    /// The frames shown that aren't handed on yet, each with its chunk's tag, in order.
    pending: VecDeque<(Arc<frame::Frame>, Option<u64>)>,
    /// The worker threads, if frames are decoded on several.
    workers: Option<Workers>,
    pool: Pool,
    /// What says whether the next frame's samples are wanted, if anything does.
    wanted: Option<Wanted>,
    /// Whether the chroma planes are left out.
    luma_only: bool,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl Decoder {
    /// A decoder at the start of a stream; `limits` bound each frame's allocations.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            position: Position::Before,
            state: State::default(),
            size: Size::default(),
            refs: [None, None, None],
            segments: Arc::new(Segments::new(0, 0)),
            tag: None,
            shown: 0,
            failed: None,
            out: Vec::new(),
            stats: Stats::default(),
            overrun: Arc::default(),
            pending: VecDeque::new(),
            workers: None,
            pool: Pool::default(),
            wanted: None,
            luma_only: false,
        }
    }

    /// [`Decoder::new`], its frames decoded on `workers`.
    pub(crate) fn on(limits: &Limits, workers: Workers) -> Self {
        Self {
            workers: Some(workers),
            ..Self::new(limits)
        }
    }

    /// Asks `wanted` just before each frame is handed on whether its samples are: a frame it says no
    /// to comes without them, its [`Frame::data`] empty. Without it all are.
    pub fn set_wanted(&mut self, wanted: impl FnMut() -> bool + 'static) {
        self.wanted = Some(Box::new(wanted));
    }

    /// Decodes the luma plane alone from the next key frame on, whose samples depend on no chroma: the
    /// chroma of the frames handed on is all mid-grey. To be asked for before the first chunk.
    pub fn set_luma_only(&mut self, luma_only: bool) {
        self.luma_only = luma_only;
    }

    /// Tags the chunks pushed from now on with `tag`, such as the place of the sample of a file they
    /// came from: each frame handed on carries the tag of the chunk that showed it.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held so far besides the frames handed on. On several threads, partitions whose
    /// symbols ran past their data may be counted only once [`Decoder::finish`] returns or the stream
    /// is refused.
    pub fn stats(&self) -> Stats {
        Stats {
            overrun_partitions: self.overrun.load(Ordering::Relaxed),
            ..self.stats
        }
    }

    /// Takes the next chunk, handing the frames that are ready to `sink`. Refuses a stream the decoder
    /// doesn't decode or that goes past the limits, and stops when the sink fails.
    ///
    /// After a refusal (`Error::Unsupported` or `Error::TooLarge`) the frame wasn't decoded, and the
    /// frames after it are dropped up to the next key frame.
    pub fn push(&mut self, chunk: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        if chunk.is_empty() {
            return Ok(());
        }
        let tag = FrameTag::read(chunk);
        if !matches!(tag, Ok(FrameTag { key: true, .. })) {
            match self.position {
                Position::Before => {
                    self.stats.skipped_frames += 1;
                    return Ok(());
                }
                Position::Lost => {
                    self.stats.dropped_frames += 1;
                    self.stats.missing_references += 1;
                    return Ok(());
                }
                Position::Within => {}
            }
        }
        match tag.and_then(|tag| self.frame(chunk, &tag)) {
            Ok(shown) => {
                self.position = Position::Within;
                self.stats.pictures += 1;
                if let Some(frame) = shown {
                    self.pending.push_back((frame, self.tag));
                }
                // As many frames may wait as workers may hold, so that none waits for the sink.
                let most = self.workers.as_ref().map_or(0, |w| w.most);
                self.deliver(sink, most)
            }
            Err(e) => {
                self.position = Position::Lost;
                self.stats.dropped_frames += 1;
                if matches!(e, Error::Unsupported { .. } | Error::TooLarge { .. }) {
                    self.wait();
                    return Err(e.into());
                }
                Ok(())
            }
        }
    }

    /// Ends the stream, handing on the frames worker threads are still decoding. On one thread every
    /// frame shown has been handed on already.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.deliver(sink, 0)?;
        self.wait();
        Ok(())
    }

    /// Waits for the frames worker threads are at, hidden ones among them, so that all is counted.
    fn wait(&self) {
        if let Some(workers) = &self.workers {
            workers.queue.wait();
        }
    }

    /// Has the frame in `data` decoded, giving it if it is shown.
    fn frame(&mut self, data: &[u8], tag: &FrameTag) -> Result<Option<Arc<frame::Frame>>, Error> {
        if tag.version > 3 {
            return Err(Error::Unsupported {
                at: 0,
                what: "a VP8 stream of a later version than 3",
            });
        }
        let begin = tag.bytes();
        let first = begin..begin + tag.first_partition as usize;
        let partition = data.get(first.clone()).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let size = tag.size.map_or(self.size, |s| Size::new(s.width, s.height));
        let new = frame::Frame::new(size, self.luma_only, &self.limits, &self.pool)?;
        let (frame, rest) = (Arc::new(new.0), new.1);
        let mut bits = BoolDecoder::new(partition);
        let h = Header::read(&mut bits, tag.key, tag.version, &mut self.state);
        if bits.overrun() {
            return Err(Error::Truncated {
                at: first.end as u64,
            });
        }
        let parts = partitions(data, first.end, h.partitions)?;
        self.size = size;
        if h.segment_probs.is_some() {
            self.segments = Arc::new(Segments::new(size.count(), 0));
        } else if tag.key {
            // A key frame that doesn't say has every macroblock in segment 0.
            self.segments = Arc::new(Segments::new(size.count(), size.mbs[1]));
        }
        let refs = if tag.key {
            [None, None, None]
        } else {
            self.refs.clone()
        };
        let (golden, altref, last) = (h.golden, h.altref, h.refresh_last);
        let job = Box::new(Job {
            mark: bits.mark(partition),
            h,
            data: data.to_vec(),
            first,
            parts,
            refs,
            segments: Arc::clone(&self.segments),
            frame: Arc::clone(&frame),
            rest,
            overrun: Arc::clone(&self.overrun),
        });
        self.keep(&frame, (golden, altref, last));
        match &self.workers {
            Some(workers) => workers.queue.push(job, workers.most),
            None => job.run(),
        }
        Ok(tag.shown.then_some(frame))
    }

    /// Makes `new` the frames it takes the place of, and the golden and altref frames those that are
    /// copied to them. The altref frame is copied first: a golden frame that becomes the altref one as
    /// that becomes the golden one stays what it was (`docs/observations/vp8.md`).
    fn keep(&mut self, new: &Arc<frame::Frame>, (golden, altref, last): (Update, Update, bool)) {
        let [old_last, old_golden, old_altref] = &mut self.refs;
        for (update, of_golden) in [(altref, false), (golden, true)] {
            let (own, other) = if of_golden {
                (&mut *old_golden, &*old_altref)
            } else {
                (&mut *old_altref, &*old_golden)
            };
            match update {
                Update::Last => own.clone_from(old_last),
                Update::Other => own.clone_from(other),
                Update::Keep | Update::This => {}
            }
        }
        let taken = [last, golden == Update::This, altref == Update::This];
        for (slot, _) in self.refs.iter_mut().zip(taken).filter(|(_, taken)| *taken) {
            *slot = Some(Arc::clone(new));
        }
    }

    /// Hands on the frames shown that are finished, in order, and waits for those beyond the first
    /// `keep`.
    fn deliver(&mut self, sink: &mut Sink<'_>, keep: usize) -> Result<(), DecodeError> {
        while let Some((frame, tag)) = self.pending.front() {
            if !frame.finished() && self.pending.len() <= keep {
                break;
            }
            if self.wanted.as_mut().is_none_or(|wanted| wanted()) {
                output::write(frame, &mut self.out);
            } else {
                self.out.clear();
            }
            let out = Frame {
                size: frame.size.shown.map(|s| s as u32),
                data: &self.out,
                order: self.shown,
                tag: *tag,
            };
            self.shown = self.shown.saturating_add(1);
            self.stats.frames += 1;
            self.pending.pop_front();
            sink(&out).map_err(|e| {
                self.failed = Some(e.kind());
                DecodeError::Write(e.kind())
            })?;
        }
        Ok(())
    }
}

/// Where the `count` partitions of coefficients are in a frame's `data`, after the first partition,
/// which ends at `end` (9.5): what is cut off them is missing.
fn partitions(data: &[u8], end: usize, count: usize) -> Result<Vec<Range<usize>>, Error> {
    let cut = Error::Truncated {
        at: data.len() as u64,
    };
    let sizes = data.get(end..end + 3 * (count - 1)).ok_or(cut)?;
    let mut at = end + sizes.len();
    let mut parts = Vec::with_capacity(count);
    for &[a, b, c] in sizes.as_chunks::<3>().0 {
        let size = u32::from_le_bytes([a, b, c, 0]) as usize;
        let to = (at + size).min(data.len());
        parts.push(at..to);
        at = to;
    }
    parts.push(at..data.len());
    Ok(parts)
}
