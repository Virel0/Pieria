//! The decoder: a stream's chunks taken in order, each frame read, reconstructed, filtered
//! and kept for the frames predicted from it, and the frames shown handed on.

mod coded;
pub(crate) mod frame;
mod job;
mod threaded;

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use pieria_core::{Error, Limits};
use pieria_headers::vp9::{self as headers, MOST_SLOTS, Stream};

use crate::error::DecodeError;
use crate::grid::Motion;
use crate::output::{self, Frame, Stats};
use crate::picture::{Pool, Shared};
use crate::probs::Probs;
use crate::tools::{Tool, Tools};
use coded::{Counted, Rows};
use threaded::Workers;
pub use threaded::{decode_threaded, default_threads};

/// Where a decoded frame goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// Says whether the samples of the next frame handed on are wanted.
type Wanted = Box<dyn FnMut() -> bool>;

/// A frame kept for prediction or for showing later.
#[derive(Debug)]
pub(crate) enum Stored {
    /// At 8 bits.
    Low(Shared<u8>),
    /// At 10 or 12 bits.
    High(Shared<u16>),
}

/// The buffers frames' planes are kept in, of each kind of sample, and those their symbols are.
#[derive(Debug, Default)]
pub(crate) struct Pools {
    bytes: Pool<u8>,
    words: Pool<u16>,
    rows: Rows,
}

/// What the frame decoded last leaves for the next one's headers and symbols (7.2, 7.2.6,
/// 8.4.3).
#[derive(Debug, Default)]
pub(crate) struct Last {
    /// `FrameWidth` and `FrameHeight`, once a frame was decoded.
    size: Option<[u32; 2]>,
    /// `show_frame`.
    shown: bool,
    /// Whether it was a key frame: `LastFrameType`.
    key: bool,
    /// `PrevMvs` and `PrevRefFrames`.
    motion: Option<Arc<Motion>>,
}

/// A VP9 stream being decoded on the processor. Give it each chunk in order, as a container
/// holds its samples (a frame, or a superframe of several), with [`Decoder::push`]; the
/// frames the stream shows go to the sink given, in output order.
///
/// It decodes profiles 0 and 2: 4:2:0 at 8, 10 or 12 bits. Profiles 1 and 3 are refused as
/// unsupported (`Error::Unsupported`) as the first frame of one comes. A stream may start
/// at a key frame or an
/// intra-only frame: frames before the first are passed over. A frame that can't be read
/// is dropped with every frame after it up to the next key frame, and counted, as the frames
/// between would be predicted from it.
///
/// Once the sink fails, the decoder is finished: every later `push` gives the sink's error
/// again and does nothing.
pub struct Decoder {
    limits: Limits,
    stream: Stream,
    /// The frame in each slot of the picture buffer.
    slots: [Option<Arc<Stored>>; MOST_SLOTS],
    /// The four frame contexts (7.2).
    contexts: [Probs; 4],
    last: Last,
    /// `PrevSegmentIds`, for a frame of the size in `last`.
    segments: Vec<u8>,
    /// The tag given for the chunks pushed now.
    tag: Option<u64>,
    shown: i32,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    out: Vec<u8>,
    stats: Stats,
    tools: Tools,
    /// What is counted of the frames whose symbols the workers read.
    counted: Arc<Counted>,
    /// The frames shown that aren't handed on yet, each with its chunk's tag, in order.
    pending: VecDeque<(Arc<Stored>, Option<u64>)>,
    /// The worker threads, if frames are reconstructed on several.
    workers: Option<Workers>,
    pools: Pools,
    /// What says whether the next frame's samples are wanted, if anything does.
    wanted: Option<Wanted>,
    /// Whether the chroma planes are left out.
    luma_only: bool,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Decoder {
    /// A decoder at the start of a stream; `limits` bound each frame's allocations.
    pub fn new(limits: &Limits) -> Self {
        let mut stream = Stream::new();
        // The frame contexts start as a reset leaves them, as such a start needs.
        stream.start_at_intra_only();
        Self {
            limits: *limits,
            stream,
            slots: Default::default(),
            contexts: Default::default(),
            last: Last::default(),
            segments: Vec::new(),
            tag: None,
            shown: 0,
            failed: None,
            out: Vec::new(),
            stats: Stats::default(),
            tools: Tools::default(),
            counted: Arc::default(),
            pending: VecDeque::new(),
            workers: None,
            pools: Pools::default(),
            wanted: None,
            luma_only: false,
        }
    }

    /// Asks `wanted` just before each frame is handed on whether its samples are: a frame it
    /// says no to comes without them, its [`Frame::data`] empty. Without it all are.
    pub fn set_wanted(&mut self, wanted: impl FnMut() -> bool + 'static) {
        self.wanted = Some(Box::new(wanted));
    }

    /// Decodes the luma plane alone from the next frame on, whose samples depend on no chroma:
    /// the chroma of the frames handed on is all mid-grey. To be asked for before the first
    /// chunk, as frames decoded with their chroma would be predicted from ones without.
    pub fn set_luma_only(&mut self, luma_only: bool) {
        self.luma_only = luma_only;
    }

    /// Tags the chunks pushed from now on with `tag`, such as the place of the sample of a
    /// file they came from: each frame handed on carries the tag of the chunk that showed it.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held so far besides the frames handed on. On several threads, tiles whose
    /// symbols ran past their data may be counted only once [`Decoder::finish`] returns or the stream is refused.
    pub fn stats(&self) -> Stats {
        Stats {
            skipped_frames: self.stream.skipped_frames(),
            missing_references: self.stream.lost_references(),
            overrun_tiles: self.stats.overrun_tiles + self.counted.overrun.load(Ordering::Relaxed),
            ..self.stats
        }
    }

    /// How often the stream used `tool` so far: counted in debug builds only, 0 otherwise.
    #[doc(hidden)]
    pub fn tool_count(&self, tool: Tool) -> u64 {
        let counted = self.counted.tools.lock();
        let counted = counted.unwrap_or_else(PoisonError::into_inner);
        self.tools.count(tool) + counted.count(tool)
    }

    /// Takes the next chunk, handing the frames it shows to `sink`. Refuses a stream the
    /// decoder doesn't decode or that goes past the limits, and stops when the sink fails.
    ///
    /// After a refusal (`Error::Unsupported` or `Error::TooLarge`) the frame wasn't decoded,
    /// and the frames after it are dropped up to the next key frame.
    pub fn push(&mut self, chunk: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        let Ok(frames) = headers::frames(chunk) else {
            self.stream.lose();
            self.stats.dropped_frames += 1;
            return Ok(());
        };
        for data in frames {
            match self.stream.frame(data) {
                Ok(None) => {}
                Ok(Some(headers::Frame::Show { slot, .. })) => {
                    self.tools.hit(Tool::ShownAgain);
                    self.show(usize::from(slot), sink)?;
                }
                Ok(Some(headers::Frame::Decode { header, decode })) => {
                    match self.decode(data, &header, &decode) {
                        Ok(()) => {
                            self.stats.pictures += 1;
                            if header.show_frame {
                                self.show(usize::from(decode.slot), sink)?;
                            }
                        }
                        Err(e) => {
                            self.stream.lose();
                            self.stats.dropped_frames += 1;
                            if matches!(e, Error::Unsupported { .. } | Error::TooLarge { .. }) {
                                self.wait();
                                return Err(e.into());
                            }
                        }
                    }
                }
                Err(_) => self.stats.dropped_frames += 1,
            }
        }
        Ok(())
    }

    /// Ends the stream, handing on the frames worker threads are still reconstructing. On
    /// one thread every frame shown has been handed on already.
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

    /// Queues the frame in `slot` to be handed on, and hands on what is ready.
    fn show(&mut self, slot: usize, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(stored) = self.slots.get(slot).cloned().flatten() else {
            return Ok(());
        };
        self.pending.push_back((stored, self.tag));
        // As many frames may wait as workers may hold, so that none waits for the sink.
        let most = self.workers.as_ref().map_or(0, |w| w.most);
        self.deliver(sink, most)
    }

    /// Hands on the frames shown that are finished, in order, and waits for those beyond
    /// the first `keep`.
    fn deliver(&mut self, sink: &mut Sink<'_>, keep: usize) -> Result<(), DecodeError> {
        while let Some((stored, tag)) = self.pending.front() {
            let done = match &**stored {
                Stored::Low(picture) => picture.is_done(),
                Stored::High(picture) => picture.is_done(),
            };
            if !done && self.pending.len() <= keep {
                break;
            }
            self.out.clear();
            let wanted = self.wanted.as_mut().is_none_or(|wanted| wanted());
            let out = wanted.then_some(&mut self.out);
            let (size, bit_depth) = match &**stored {
                Stored::Low(picture) => output::hand_on(picture, out),
                Stored::High(picture) => output::hand_on(picture, out),
            };
            let frame = Frame {
                size: size.map(|s| s as u32),
                bit_depth: bit_depth as u8,
                data: &self.out,
                order: self.shown,
                tag: *tag,
            };
            self.shown += 1;
            self.stats.frames += 1;
            self.pending.pop_front();
            sink(&frame).map_err(|e| {
                self.failed = Some(e.kind());
                DecodeError::Write(e.kind())
            })?;
        }
        Ok(())
    }
}
