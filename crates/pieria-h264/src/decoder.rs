//! [`Decoder`]: an H.264 stream taken a NAL unit at a time, decoded picture by picture, and the
//! pictures handed on in output order through the decoded picture buffer of `pieria-headers`.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, MOST_SLOTS, Output, Pps, SliceHeader, Sps, Structure, parse_picture, parse_sequence,
    picture_ids, slice_pps_id,
};

use crate::error::{DecodeError, unsupported};
use crate::frame::Pool;
use crate::output::{Frame, Stats, planar, semi_planar};
use crate::sample::at_depth;
use crate::store::Stored;

mod checks;
mod conceal;
mod job;
mod ledger;
mod picture;
mod queue;
mod threaded;

use job::{Done, Worker};
use ledger::Ledger;
use picture::Pending;
use threaded::Workers;
pub use threaded::{decode_threaded, default_threads};

/// NAL unit types (table 7-1).
const NON_IDR: u8 = 1;
const PARTITION_A: u8 = 2;
const PARTITION_C: u8 = 4;
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Types that begin a new access unit when they follow a picture's slices (7.4.1.2.3).
const ENDS_PICTURE: [u8; 11] = [6, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18];
/// The largest parameter set IDs, plus one.
const SPS_IDS: usize = 32;
const PPS_IDS: usize = 256;

/// Where a decoded picture goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// An H.264 stream being decoded on the processor. Give it each NAL unit in order, whole with
/// its header byte and without its start code, with [`Decoder::push`], then call
/// [`Decoder::finish`]; decoded pictures go to the sink given, in output order.
///
/// It decodes the Constrained Baseline, Baseline, Main, High and High 10 profiles at 4:2:0 and
/// 8, 9 or 10 bits, in frames, MBAFF frames and field pictures: the two fields of a frame are handed on woven
/// into one frame, and a field whose other field never comes isn't handed on. Slice groups,
/// data partitioning, SP and SI slices, and other profiles, chroma formats and bit depths are
/// refused as unsupported (`Error::Unsupported`) as the first picture needing them begins. A stream may start anywhere: slices before the parameter sets they name are skipped,
/// and pictures referring to pictures that aren't there predict from another picture instead,
/// which is counted.
///
/// Once the sink fails, the decoder is finished: every later `push` and `finish` gives the
/// sink's error again and does nothing, and the stats stay as they were when it failed, on any
/// number of threads.
#[derive(Debug)]
pub struct Decoder {
    limits: Limits,
    sequences: Vec<Option<Kept<Sps>>>,
    pictures: Vec<Option<Kept<Pps>>>,
    dpb: Dpb,
    /// The last slice read, of the picture being decoded or of one being left out.
    last: Option<SliceHeader>,
    current: Option<Pending>,
    /// The picture in each slot.
    stores: Vec<Option<Stored>>,
    /// Whether each slot's picture was decoded, rather than filled for a gap: only decoded
    /// pictures are put out.
    decoded: [bool; MOST_SLOTS],
    /// For each slot filled for a gap in `frame_num`, that frame's `frame_num`.
    concealed: [Option<u32>; MOST_SLOTS],
    /// The tag given for the units pushed now, and each slot's picture's.
    tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    /// The slot of the last reference picture decoded.
    last_reference: Option<usize>,
    /// What decodes pictures on the calling thread, with no workers.
    worker: Worker,
    /// The worker threads pictures go to, if any.
    workers: Option<Workers>,
    /// Buffers of pictures no longer needed.
    pool: Pool,
    /// A mid-grey picture that missing references stand for.
    grey: Option<Stored>,
    next_id: i32,
    /// Pictures put out, to hand on in order once each is finished.
    ready: VecDeque<Ready>,
    /// What each picture's decoding found, by its place in decoding order.
    ledger: Ledger,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    /// For tests: every picture's worker panics.
    #[cfg(test)]
    pub(crate) panic_jobs: bool,
    out: Vec<u8>,
    /// Whether frames are handed on as three planes rather than as NV12 or P010.
    planar: bool,
    /// Whether they are handed on with `data` empty.
    in_place: bool,
    stats: Stats,
}

impl Decoder {
    /// A decoder at the start of a stream; `limits` bound each picture's allocations and the
    /// parameter sets.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            sequences: vec![None; SPS_IDS],
            pictures: vec![None; PPS_IDS],
            dpb: Dpb::new(),
            last: None,
            current: None,
            stores: vec![None; MOST_SLOTS],
            decoded: [false; MOST_SLOTS],
            concealed: [None; MOST_SLOTS],
            tag: None,
            tags: [None; MOST_SLOTS],
            last_reference: None,
            worker: Worker::default(),
            workers: None,
            pool: Pool::default(),
            grey: None,
            next_id: 0,
            ready: VecDeque::new(),
            ledger: Ledger::default(),
            failed: None,
            #[cfg(test)]
            panic_jobs: false,
            out: Vec::new(),
            planar: false,
            in_place: false,
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures whose first slice they hold carry it when handed on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Hands frames on as three planes, Y, Cb then Cr, rather than as NV12 or P010, for a sink that
    /// wants them apart: each line is then copied as it is, with no interleaving to undo.
    pub fn set_planar(&mut self, planar: bool) {
        self.planar = planar;
    }

    /// Hands frames on with their `data` empty, for a sink that reads them with
    /// [`Frame::write_planar`], [`Frame::row`] or [`Frame::pack`]: the samples are then not copied for it first.
    pub fn set_in_place(&mut self, in_place: bool) {
        self.in_place = in_place;
    }

    /// What the stream held besides its pictures, so far. With worker threads, the damaged
    /// slices and concealed macroblocks of pictures still with the workers aren't counted yet;
    /// once the stream is finished the totals are those of one thread.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Whether a picture has begun and not ended: after a slice, whether the decoder took it, or a
    /// slice before it, as a picture's rather than passing over them all.
    pub fn in_picture(&self) -> bool {
        self.current.is_some()
    }

    /// Takes the next NAL unit, whole with its header byte, handing pictures to `sink` as they
    /// are ready, in output order. Refuses a stream the decoder doesn't decode, and stops when
    /// the sink fails.
    pub fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.take(nal, sink).map_err(|e| self.settle(sink, e))
    }

    /// Takes one NAL unit, as [`Decoder::push`] says.
    fn take(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(&header) = nal.first() else {
            return Ok(());
        };
        if header & 0x80 != 0 {
            return Ok(()); // forbidden_zero_bit: not a unit H.264 defines
        }
        let kind = header & 0x1F;
        if ENDS_PICTURE.contains(&kind) {
            self.end_picture(sink)?;
            self.last = None;
        }
        match kind {
            NON_IDR | IDR => self.slice(nal, sink),
            PARTITION_A..=PARTITION_C => Err(unsupported("H.264 data partitioning")),
            SPS => {
                self.sequence(nal);
                Ok(())
            }
            PPS => {
                self.picture_set(nal);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Before `error` ends the stream: one thread would have decoded and handed on every
    /// picture before it, so the workers finish theirs, and what is queued is handed on as far
    /// as that goes. Gives the error to end with: the sink's if it fails at one of those, as
    /// one thread would have met it first. A sink that failed isn't called again.
    fn settle(&mut self, sink: &mut Sink<'_>, error: DecodeError) -> DecodeError {
        if self.failed.is_some() {
            return error;
        }
        let Some(workers) = self.workers.as_mut() else {
            return error;
        };
        if let Ok(found) = workers.drain() {
            found.into_iter().for_each(|d| self.take_back(Some(d)));
        }
        self.hand_on(sink, true).err().unwrap_or(error)
    }

    /// Ends the stream: decodes the last picture and hands on every picture still waiting.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.end_picture(sink).map_err(|e| self.settle(sink, e))?;
        let flushed = self.dpb.flush();
        self.output(&flushed, sink)?;
        // Each picture goes out as the workers finish it, not once all are finished: the
        // pictures read ahead of the workers would each be held until the last was done.
        while let Some(done) = self.workers.as_mut().and_then(Workers::next) {
            self.take_back(Some(done?));
            self.hand_on(sink, false)?;
        }
        self.hand_on(sink, true)?;
        self.last = None;
        self.last_reference = None;
        self.concealed = [None; MOST_SLOTS];
        Ok(())
    }

    /// Keeps a sequence parameter set; a changed one replaces the old, and the picture
    /// parameter sets read under the old one are read again under it.
    fn sequence(&mut self, nal: &[u8]) {
        let Ok(sps) = parse_sequence(nal, &self.limits) else {
            return;
        };
        let id = usize::from(sps.seq_parameter_set_id);
        let Some(entry) = self.sequences.get_mut(id) else {
            return;
        };
        if entry.as_ref().is_some_and(|k| k.nal == nal) {
            return;
        }
        let set = Arc::new(sps);
        *entry = Some(Kept {
            nal: nal.to_vec(),
            set: Arc::clone(&set),
        });
        for kept in &mut self.pictures {
            let Some(k) = kept
                .as_ref()
                .filter(|k| usize::from(k.set.seq_parameter_set_id) == id)
            else {
                continue;
            };
            let again = parse_picture(&k.nal, &set, &self.limits).ok();
            *kept = again.map(|pps| Kept {
                nal: k.nal.clone(),
                set: Arc::new(pps),
            });
        }
    }

    /// Keeps a picture parameter set, read under the sequence parameter set it names.
    fn picture_set(&mut self, nal: &[u8]) {
        let Ok((id, sps_id)) = picture_ids(nal) else {
            return;
        };
        let Some(Some(sps)) = self.sequences.get(usize::from(sps_id)) else {
            return;
        };
        let Ok(pps) = parse_picture(nal, &sps.set, &self.limits) else {
            return;
        };
        let Some(entry) = self.pictures.get_mut(usize::from(id)) else {
            return;
        };
        if entry.as_ref().is_none_or(|k| k.nal != nal) {
            *entry = Some(Kept {
                nal: nal.to_vec(),
                set: Arc::new(pps),
            });
        }
    }

    /// The parameter sets a slice names, if the stream sent them.
    fn sets_for(&self, nal: &[u8]) -> Option<(Arc<Sps>, Arc<Pps>)> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps = self
            .sequences
            .get(usize::from(pps.set.seq_parameter_set_id))?
            .as_ref()?;
        Some((Arc::clone(&sps.set), Arc::clone(&pps.set)))
    }

    /// Hands on the pictures `out` names, but any whose slot holds no decoded picture, or a
    /// field without its other field: each joins the queue of pictures to hand on, which goes
    /// out in order as its pictures are finished.
    fn output(&mut self, out: &[Output], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        for o in out {
            let slot = usize::from(o.slot);
            if self.decoded.get(slot) != Some(&true) {
                continue;
            }
            let Some(Some(stored)) = self.stores.get(slot) else {
                continue;
            };
            // An unpaired field isn't handed on, as ffmpeg's decoder doesn't hand one on.
            if !stored.whole() {
                continue;
            }
            self.ready.push_back(Ready {
                stored: stored.clone(),
                order: o.order.picture(),
                tag: self.tags.get(slot).copied().flatten(),
                stats: self.stats,
                decoded: self.ledger.next(),
            });
        }
        self.hand_on(sink, false)
    }

    /// Hands on the queued pictures from the front that are finished, waiting for the front
    /// one while more are queued than may be decoding, or for all of them when `all`.
    fn hand_on(&mut self, sink: &mut Sink<'_>, all: bool) -> Result<(), DecodeError> {
        // As many finished ones as may be decoding at once wait for the front one: fewer stall
        // the workers, more hold more pictures. Those read ahead of the workers hold none.
        let most = self.workers.as_ref().map_or(0, Workers::most);
        while let Some(front) = self.ready.front() {
            if !front.stored.finished() {
                // Those read ahead of the workers and not begun hold no samples yet.
                let held = || self.ready.iter().filter(|r| r.stored.begun()).count();
                if !all && (self.ready.len() <= most || held() <= most) {
                    return Ok(());
                }
            }
            // Pictures are taken back only as long as the front one needs it, so no more are
            // begun while it is waited for than when none was read ahead.
            if self
                .workers
                .as_ref()
                .is_some_and(|w| w.held_up(&front.stored))
                && let Some(done) = self.workers.as_mut().and_then(Workers::next)
            {
                self.take_back(Some(done?));
                continue;
            }
            let Some(r) = self.ready.pop_front() else {
                return Ok(());
            };
            let crop = r.stored.crop;
            r.stored.wait_all();
            let view = r.stored.view(Structure::Frame);
            let bits = view.bits();
            if self.in_place {
                self.out.clear();
            } else {
                at_depth!(bits, S => {
                    let to = if self.planar { planar::<S> } else { semi_planar::<S> };
                    to(view, crop, &mut self.out);
                });
            }
            let frame = Frame {
                size: [crop[2] as u32, crop[3] as u32],
                bit_depth: bits as u8,
                data: &self.out,
                order: r.order,
                tag: r.tag,
                picture: (view, crop),
                stored: &r.stored,
            };
            if let Err(e) = sink(&frame) {
                self.failed_at(r);
                self.failed = Some(e.kind());
                return Err(DecodeError::Write(e.kind()));
            }
            self.stats.frames += 1;
            self.ledger
                .settle_before(self.ready.front().map_or(r.decoded, |f| f.decoded));
        }
        Ok(())
    }

    /// Waits until `stored` is finished, first taking pictures back from the workers for as
    /// long as it needs that ([`Workers::held_up`]).
    fn wait_for(&mut self, stored: &Stored) -> Result<(), DecodeError> {
        while self.workers.as_ref().is_some_and(|w| w.held_up(stored)) {
            let Some(done) = self.workers.as_mut().and_then(Workers::next) else {
                break;
            };
            self.take_back(Some(done?));
        }
        stored.wait_all();
        Ok(())
    }

    /// Adds what a picture's decoding found, if one came back, to the stats.
    fn take_back(&mut self, found: Option<Done>) {
        if let Some(d) = found {
            self.stats.damaged_slices += d.damaged_slices;
            self.stats.concealed_macroblocks += d.concealed_macroblocks;
            self.ledger.record(d.index, d);
        }
        // Only pictures from the first one waiting to be handed on may be asked about apart,
        // so the ledger holds no more than the pictures in flight and waiting.
        let first = self.ready.front().map_or(self.ledger.next(), |r| r.decoded);
        self.ledger.settle_before(first);
    }

    /// Sets the stats to what they were when `r`, whose handing on just failed, was put out,
    /// as one thread stops there: pictures decoded on threads after it don't count.
    fn failed_at(&mut self, r: Ready) {
        let (stats, decoded) = (r.stats, r.decoded);
        // Waiting again, it keeps the ledger from summing the pictures after it into those before.
        self.ready.push_front(r);
        if let Some(Ok(found)) = self.workers.as_mut().map(Workers::drain) {
            found.into_iter().for_each(|d| self.take_back(Some(d)));
        }
        let found = self.ledger.sum_before(decoded);
        self.stats = Stats {
            frames: self.stats.frames,
            damaged_slices: found.damaged_slices,
            concealed_macroblocks: found.concealed_macroblocks,
            ..stats
        };
        self.ready.clear();
    }
}

/// A picture the decoded picture buffer put out, waiting to be handed on.
#[derive(Debug)]
struct Ready {
    stored: Stored,
    order: i32,
    tag: Option<u64>,
    /// The stats as they stood when it was put out, and how many pictures were decoded by then.
    stats: Stats,
    decoded: u64,
}
