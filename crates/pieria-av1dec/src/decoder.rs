//! [`Decoder`]: an AV1 stream taken a temporal unit at a time, its frames decoded and the
//! frames it shows handed on, with the reference slots of `pieria-headers`.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use pieria_core::{Error, Limits};
use pieria_headers::av1::{self as headers, MOST_SLOTS, Stream, kind, obus_within};

use crate::error::{DecodeError, unsupported};
use crate::finished::Finished;
use crate::output::{Frame, Stats};
use crate::pool::Pools;
use crate::tools::Tools;

mod events;
mod filters;
mod frame;
mod grained;
mod job;
mod merge;
mod queue;
mod setup;
mod threaded;
mod tiles;
mod wave;

use events::Event;
use frame::{Found, decode_frame};
use job::Task;
use setup::Setup;
pub(crate) use setup::Stored;
#[cfg(test)]
pub(crate) use setup::frame_ctx;
use threaded::Workers;
pub use threaded::{decode_threaded, default_threads};
#[cfg(test)]
pub(crate) use tiles::End;
use tiles::FromUnit;
pub(crate) use tiles::TileSource;

/// Where a decoded frame goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// Says whether the samples of the next frame to hand on are wanted ([`Decoder::set_wanted`]).
pub type Wanted = Box<dyn FnMut() -> bool>;

/// An AV1 stream being decoded on the processor. Give it each temporal unit in order, in the
/// low overhead bitstream format (as MP4 and Matroska hold their samples), with
/// [`Decoder::push`], then call [`Decoder::finish`]; the frames the stream shows go to the
/// sink given, in output order.
///
/// It decodes the Main profile: 4:2:0 and monochrome at 8 or 10 bits. The High and
/// Professional profiles and large scale tile decoding are refused as unsupported
/// (`Error::Unsupported`) as the first frame needing them comes. A stream may start anywhere:
/// frames before the first key frame are passed over, and a temporal unit that can't be read
/// is dropped whole and counted.
///
/// Once the sink fails, the decoder is finished: every later `push` and `finish` gives the
/// sink's error again and does nothing.
pub struct Decoder {
    limits: Limits,
    stream: Stream,
    /// The frame in each slot of the picture buffer.
    slots: [Option<Arc<Stored>>; MOST_SLOTS],
    /// The frame decoded last, which a damaged tile is concealed from.
    last: Option<Arc<Stored>>,
    /// `Quantizer_Matrix`, derived when the first frame using quantizer matrices comes.
    qmatrix: Option<Arc<Vec<u8>>>,
    /// The tag given for the units pushed now.
    tag: Option<u64>,
    shown: i32,
    /// Whether film grain is added to the frames handed on.
    film_grain: bool,
    /// Asked before each frame is handed on whether its samples are wanted.
    wanted: Option<Wanted>,
    tools: Tools,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    out: Vec<u8>,
    pools: Pools,
    stats: Stats,
    /// The units dropped among those pushed, counted at once.
    dropped: u64,
    /// What the units pushed led to and isn't counted or handed on yet, in order.
    pending: VecDeque<Event>,
    /// The worker threads, if frames decode on several.
    workers: Option<Workers>,
    /// Makes every job of the workers panic.
    #[cfg(test)]
    panic_jobs: bool,
    /// Sets [`Finished::only_first`] of each frame decoded on one thread.
    #[cfg(test)]
    only_first: bool,
    /// Why the last unit dropped was unreadable, for the tests' crafted streams.
    #[cfg(test)]
    pub(crate) last_dropped: Option<String>,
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
        // SVT-AV1 writes them, and each frame's memory is its own here.
        stream.larger_frames = true;
        Self {
            limits: *limits,
            stream,
            slots: Default::default(),
            last: None,
            qmatrix: None,
            tag: None,
            shown: 0,
            film_grain: true,
            wanted: None,
            tools: Tools::default(),
            failed: None,
            out: Vec::new(),
            pools: Pools::default(),
            stats: Stats::default(),
            dropped: 0,
            pending: VecDeque::new(),
            workers: None,
            #[cfg(test)]
            panic_jobs: false,
            #[cfg(test)]
            only_first: false,
            #[cfg(test)]
            last_dropped: None,
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the frame a unit shows carries it when handed on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Chooses the operating point to decode (`choose_operating_point( )`), 0 by default;
    /// call it before the first unit.
    pub fn set_operating_point(&mut self, point: usize) {
        self.stream.operating_point = point;
    }

    /// Chooses whether the film grain a stream describes is added to the frames handed on,
    /// as the stream means them to be seen; it is by default. Without it the frames are the
    /// ones the stream predicts from.
    pub fn set_film_grain(&mut self, apply: bool) {
        self.film_grain = apply;
    }

    /// Has each frame's samples written only where `wanted`, asked just before the frame is
    /// handed on, says so: a frame it passes over reaches the sink with its size and order and
    /// no samples (`data` empty), which saves writing frames the caller won't look at. None,
    /// as at the start, writes every frame.
    pub fn set_wanted(&mut self, wanted: Option<Wanted>) {
        self.wanted = wanted;
    }

    /// What the stream held besides its frames, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// How many of the units pushed so far were dropped. [`Stats::dropped_units`] counts one on
    /// several threads only once the frames before it are handed on; a caller that asks what
    /// became of the unit it just pushed needs it at once.
    pub fn units_dropped(&self) -> u64 {
        self.dropped
    }

    /// How many frames of the units pushed so far were passed over, at once as
    /// [`Decoder::units_dropped`] counts; [`Stats::skipped_pictures`] comes to the same.
    pub fn frames_skipped(&self) -> u64 {
        self.stream.skipped_frames()
    }

    /// How often the stream so far used `tool`, in debug builds, which count them.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn tool_count(&self, tool: crate::Tool) -> u64 {
        self.tools.count(tool)
    }

    /// `RefOrderHint`, for a test's writer of frame headers.
    #[cfg(test)]
    pub(crate) fn ref_order_hints(&self) -> [u8; 8] {
        let slots = &self.stream.refs().slots;
        std::array::from_fn(|i| slots[i].order_hint)
    }

    /// Takes the next temporal unit, handing the frame it shows to `sink`. Refuses a stream
    /// the decoder doesn't decode, and stops when the sink fails.
    ///
    /// After a refusal (`Error::Unsupported` or `Error::TooLarge`) the stream is over for
    /// this decoder: the unit's headers have been taken but its frame was not decoded, so
    /// later units would predict from frames that aren't there. Start again with a new
    /// decoder, at a key frame, if the rest is wanted.
    pub fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.push_from(unit, &mut FromUnit(unit), sink)
    }

    /// [`Decoder::push`], with the tiles' symbols taken from `source`.
    pub(crate) fn push_from<T: TileSource>(
        &mut self,
        unit: &[u8],
        source: &mut T,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        let read = self.read_unit(unit);
        self.pending
            .push_back(Event::Read(self.stream.skipped_frames()));
        let frames = match read {
            Ok(frames) => frames,
            Err(e @ (Error::Unsupported { .. } | Error::TooLarge { .. })) => {
                return self.refuse(e.into(), sink);
            }
            Err(e) => {
                #[cfg(test)]
                {
                    self.last_dropped = Some(e.to_string());
                }
                let _ = e;
                self.dropped += 1;
                self.pending.push_back(Event::Dropped);
                return self.deliver(sink, false);
            }
        };
        let mut data = None;
        for frame in &frames {
            if let Some(decode) = &frame.decode {
                let decoded = self.setup(frame, decode).and_then(|setup| {
                    if self.workers.is_some() {
                        let data = data.get_or_insert_with(|| Arc::from(unit));
                        self.send(setup, Arc::clone(data))
                    } else {
                        self.decode(&setup, source)
                    }
                });
                match decoded {
                    Ok(stored) => self.keep(decode.slot, stored),
                    Err(e) => return self.refuse(e, sink),
                }
            }
            if let Some(shown) = &frame.shown {
                match self.showing(shown) {
                    Ok(showing) => self.pending.push_back(Event::Shown(Box::new(showing))),
                    Err(e) => return self.refuse(e, sink),
                }
            }
            self.deliver(sink, false)?;
        }
        self.deliver(sink, false)
    }

    /// Ends the stream with the refusal `why`, once what came before it is handed on: the
    /// sink may fail at that, which then ends it as it would have on one thread.
    fn refuse(&mut self, why: DecodeError, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.deliver(sink, true)?;
        Err(why)
    }

    /// Decodes the frame of `setup` on this thread. Gives what is kept of it.
    fn decode<T: TileSource>(
        &mut self,
        setup: &Setup,
        source: &mut T,
    ) -> Result<Arc<Stored>, DecodeError> {
        let (mut found, mut tools) = (Found::default(), Tools::default());
        #[allow(unused_mut, reason = "a test changes it")]
        let mut stored = decode_frame(source, setup, &mut found, &mut tools)?;
        #[cfg(test)]
        {
            stored.picture.only_first = self.only_first;
        }
        let report = Arc::new(OnceLock::from((found, tools)));
        self.pending
            .push_back(Event::Decoded(setup.missing, report));
        Ok(Arc::new(stored))
    }

    /// Hands the frame of `setup`, whose tiles are in `unit`, to the workers. Gives what is
    /// kept of it, which they fill.
    fn send(&mut self, setup: Setup, unit: Arc<[u8]>) -> Result<Arc<Stored>, DecodeError> {
        let Some(workers) = &mut self.workers else {
            return Err(Error::Thread.into());
        };
        let picture = Finished::new(setup.shape());
        let stored = Arc::new(Stored::new(&setup.ctx_unread(), picture));
        let missing = setup.missing;
        #[allow(unused_mut, reason = "a test changes it")]
        let mut task = Task::new(setup, unit, Arc::clone(&stored));
        #[cfg(test)]
        {
            task.panics = self.panic_jobs;
        }
        let report = Arc::clone(&task.report);
        workers.queue.send(task)?;
        workers.pending += 1;
        self.pending.push_back(Event::Decoded(missing, report));
        Ok(stored)
    }

    /// Puts a frame in its slot of the picture buffer.
    fn keep(&mut self, slot: u8, stored: Arc<Stored>) {
        self.last = Some(Arc::clone(&stored));
        if let Some(slot) = self.slots.get_mut(usize::from(slot)) {
            *slot = Some(stored);
        }
    }

    /// Ends the stream, handing on the frames still with the worker threads. On one thread
    /// every frame shown has been handed on already: AV1 shows each frame in the unit that
    /// completes it.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.deliver(sink, true)?;
        self.slots = Default::default();
        self.last = None;
        Ok(())
    }

    /// The frames of a temporal unit, as the stream's headers describe them.
    fn read_unit(&mut self, unit: &[u8]) -> Result<Vec<headers::Frame>, Error> {
        let obus = obus_within(unit, &self.limits)?;
        if obus.iter().any(|o| o.obu_type == kind::TILE_LIST) {
            return Err(Error::Unsupported {
                at: 0,
                what: "AV1 large scale tile decoding",
            });
        }
        let frames = self.stream.obus(&obus, &self.limits)?;
        let decodes = frames.iter().any(|f| f.decode.is_some());
        if decodes
            && self
                .stream
                .sequence()
                .is_some_and(|seq| seq.seq_profile != 0)
        {
            return Err(Error::Unsupported {
                at: 0,
                what: "an AV1 profile other than Main",
            });
        }
        Ok(frames)
    }
}

/// Refuses what this decoder doesn't do yet.
fn check(what: bool, name: &'static str) -> Result<(), DecodeError> {
    if what { Err(unsupported(name)) } else { Ok(()) }
}
