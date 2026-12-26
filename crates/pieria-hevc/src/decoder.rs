//! [`Decoder`]: an HEVC stream taken a NAL unit at a time, decoded picture by picture, and the
//! pictures handed on in output order through the decoded picture buffer of `pieria-headers`.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::hevc::{
    Dpb, MOST_SLOTS, NalHeader, Output, Pps, Sps, nal_header, parse_picture, parse_sequence,
    parse_slice_header, picture_ids, slice_pps_id,
};

use crate::error::DecodeError;
use crate::finished::{Picture, Pool};
use crate::layout::Layout;
use crate::output::{Crop, Frame, Stats, write};
use crate::tools::Tools;
use crate::transform::Factors;

mod checks;
mod job;
mod ledger;
mod picture;
mod threaded;

use job::{Done, Worker};
use ledger::Ledger;
use picture::Pending;
use threaded::Workers;
pub use threaded::{decode_threaded, default_threads};

/// The largest parameter set IDs, plus one.
const SPS_IDS: usize = 16;
const PPS_IDS: usize = 64;

/// Where a decoded picture goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// The picture in a slot of the decoded picture buffer.
#[derive(Debug, Clone)]
struct Stored {
    picture: Arc<Picture>,
    /// Its order count, which the grey picture shared by all those made up can't hold.
    poc: i32,
}

/// What a picture is decoded under, worked out once for the pictures that share it.
#[derive(Debug, Clone)]
struct Shared {
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    layout: Arc<Layout>,
    factors: Option<Arc<Factors>>,
}

/// An HEVC stream being decoded on the processor. Give it each NAL unit in order, whole with
/// its two-byte header and without its start code, with [`Decoder::push`], then call
/// [`Decoder::finish`]; decoded pictures go to the sink given, in output order.
///
/// It decodes the Main and Main 10 profiles: 4:2:0 at 8 or 10 bits. Other chroma formats and
/// bit depths, the range extensions' tools, and tiles together with wavefronts are refused as
/// unsupported (`Error::Unsupported`) as the first picture needing them begins. A stream may start
/// anywhere: slice segments before the parameter sets they name are skipped, as are the
/// pictures H.265 leaves out where decoding starts, and a reference picture that isn't there
/// is stood for by a grey one, which is counted. Only the base layer is decoded.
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
    current: Option<Pending>,
    /// Whether the picture whose segments come is being left out: they are passed over
    /// without being counted.
    leaving_out: bool,
    /// The picture in each slot, and whether it was decoded rather than made up for a
    /// reference that isn't there: only decoded pictures are put out.
    stores: Vec<Option<Stored>>,
    decoded: [bool; MOST_SLOTS],
    /// Where each slot's picture is cropped.
    crops: [[usize; 4]; MOST_SLOTS],
    /// The tag given for the units pushed now, and each slot's picture's.
    tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    /// What the last picture was decoded under, for the next if it names the same sets.
    shared: Option<Shared>,
    /// The last picture decoded, which lost blocks are concealed from.
    last: Option<Arc<Picture>>,
    /// A mid-grey picture that stands for the references that aren't there, one for them all:
    /// a stream can name very many, which pictures waiting for a worker would keep.
    grey: Option<Arc<Picture>>,
    /// What decodes pictures on the calling thread, with no workers.
    worker: Worker,
    /// The worker threads pictures go to, if any.
    workers: Option<Workers>,
    /// Pictures put out, to hand on in order once each is finished.
    ready: VecDeque<Ready>,
    /// What each picture's decoding found.
    ledger: Ledger,
    /// Buffers of finished pictures no longer needed.
    pool: Pool,
    tools: Tools,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    /// For tests: every picture's worker panics.
    #[cfg(test)]
    panic_jobs: bool,
    out: Vec<u8>,
    /// Whether frames are handed on with `data` empty.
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
            current: None,
            leaving_out: false,
            stores: vec![None; MOST_SLOTS],
            decoded: [false; MOST_SLOTS],
            crops: [[0; 4]; MOST_SLOTS],
            tag: None,
            tags: [None; MOST_SLOTS],
            shared: None,
            last: None,
            grey: None,
            worker: Worker::default(),
            workers: None,
            ready: VecDeque::new(),
            ledger: Ledger::default(),
            pool: Pool::default(),
            tools: Tools::default(),
            failed: None,
            #[cfg(test)]
            panic_jobs: false,
            out: Vec::new(),
            in_place: false,
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures whose first slice segment they hold carry it when handed
    /// on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Hands frames on with their `data` empty, for a sink that reads them with [`Frame::row`] or
    /// [`Frame::pack`]: the samples are then not copied for it first.
    pub fn set_in_place(&mut self, in_place: bool) {
        self.in_place = in_place;
    }

    /// What the stream held besides its pictures, so far. On several threads, the damaged
    /// slices and concealed blocks of pictures still with the workers aren't counted yet; once
    /// the stream is finished the totals are those of one thread.
    pub fn stats(&self) -> Stats {
        // With the damage found so far in a picture being decoded on this thread.
        let found = self.worker.found;
        Stats {
            damaged_slices: self.stats.damaged_slices + found.damaged_slices,
            concealed_blocks: self.stats.concealed_blocks + found.concealed_blocks,
            ..self.stats
        }
    }

    /// How often the stream so far used `tool`, in debug builds, which count them.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn tool_count(&self, tool: crate::Tool) -> u64 {
        self.tools.count(tool)
    }

    /// Takes the next NAL unit, whole with its two-byte header, handing pictures to `sink` as
    /// they are ready, in output order. Refuses a stream the decoder doesn't decode, and stops
    /// when the sink fails.
    pub fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.take(nal, sink).map_err(|e| self.settle(sink, e))
    }

    /// Takes one NAL unit, as [`Decoder::push`] says.
    fn take(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Ok(header) = nal_header(nal) else {
            return Ok(());
        };
        if header.nuh_layer_id != 0 {
            return Ok(());
        }
        match header.nal_unit_type {
            NalHeader::SPS => self.sequence(nal),
            NalHeader::PPS => self.picture_set(nal),
            NalHeader::EOS | NalHeader::EOB => {
                self.end_picture(sink)?;
                self.dpb.end_of_sequence();
            }
            _ if header.is_slice() => return self.segment(nal, sink),
            _ => {}
        }
        Ok(())
    }

    /// Ends the stream: decodes the last picture and hands on every picture still waiting.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.end_picture(sink).map_err(|e| self.settle(sink, e))?;
        if let Some(w) = self.workers.as_mut() {
            w.drain()?.into_iter().for_each(|d| self.take_back(&d));
        }
        let flushed = self.dpb.flush();
        self.output(&flushed, sink)?;
        self.hand_on(sink, true)?;
        self.stores.iter_mut().for_each(|s| *s = None);
        self.decoded = [false; MOST_SLOTS];
        self.last = None;
        Ok(())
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
            found.into_iter().for_each(|d| self.take_back(&d));
        }
        self.hand_on(sink, true).err().unwrap_or(error)
    }

    /// Keeps a sequence parameter set; a changed one replaces the old, and the picture
    /// parameter sets read under the old one are read again under it.
    fn sequence(&mut self, nal: &[u8]) {
        let Ok(sps) = parse_sequence(nal, &self.limits) else {
            return;
        };
        let id = sps.sps_seq_parameter_set_id;
        let Some(entry) = self.sequences.get_mut(usize::from(id)) else {
            return;
        };
        if entry.as_ref().is_some_and(|k| k.nal == nal) {
            return;
        }
        let sps = Arc::new(sps);
        *entry = Some(Kept {
            nal: nal.to_vec(),
            set: Arc::clone(&sps),
        });
        for kept in &mut self.pictures {
            let Some(k) = kept
                .as_ref()
                .filter(|k| k.set.pps_seq_parameter_set_id == id)
            else {
                continue;
            };
            *kept = parse_picture(&k.nal, &sps).ok().map(|pps| Kept {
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
        let Ok(pps) = parse_picture(nal, &sps.set) else {
            return;
        };
        if let Some(entry) = self.pictures.get_mut(usize::from(id))
            && entry.as_ref().is_none_or(|k| k.nal != nal)
        {
            *entry = Some(Kept {
                nal: nal.to_vec(),
                set: Arc::new(pps),
            });
        }
    }

    /// The parameter sets a slice segment names, if the stream sent them.
    fn sets_for(&self, nal: &[u8]) -> Option<(Arc<Sps>, Arc<Pps>)> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps_id = pps.set.pps_seq_parameter_set_id;
        let sps = self.sequences.get(usize::from(sps_id))?.as_ref()?;
        Some((Arc::clone(&sps.set), Arc::clone(&pps.set)))
    }

    /// Takes a slice segment: begins its picture if it is the picture's first, then takes
    /// it into the picture.
    fn segment(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        // first_slice_segment_in_pic_flag, the payload's first bit.
        let first = nal.get(2).is_some_and(|b| b & 0x80 != 0);
        if first {
            self.end_picture(sink)?;
            let Some((sps, pps)) = self.sets_for(nal) else {
                self.stats.skipped_slices += 1;
                return Ok(());
            };
            let Ok(header) = parse_slice_header(nal, &sps, &pps, None, &self.limits) else {
                self.stats.skipped_slices += 1;
                return Ok(());
            };
            self.begin_picture(sps, pps, &header, sink)?;
            self.take_segment(nal, header);
            return Ok(());
        }
        let Some(current) = self.current.as_mut() else {
            if !self.leaving_out {
                self.stats.skipped_slices += 1;
            }
            return Ok(());
        };
        // A dependent segment continues the segment before it, so once one is lost the
        // dependent ones after it are too, until an independent segment comes.
        let independent = current.independent();
        let (sps, pps) = (&current.shared.sps, &current.shared.pps);
        let Ok(header) = parse_slice_header(nal, sps, pps, independent, &self.limits) else {
            current.lose_slice();
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        self.take_segment(nal, header);
        Ok(())
    }

    /// Hands on the pictures `out` names, but any whose slot holds no decoded picture: each
    /// joins the queue of pictures to hand on, which goes out in order as they are finished.
    fn output(&mut self, out: &[Output], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        for o in out {
            let slot = usize::from(o.slot);
            if self.decoded.get(slot) != Some(&true) {
                continue;
            }
            let (Some(Some(stored)), Some(&crop)) = (self.stores.get(slot), self.crops.get(slot))
            else {
                continue;
            };
            self.ready.push_back(Ready {
                picture: Arc::clone(&stored.picture),
                crop,
                order: o.poc,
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
        // As many as may be decoding at once wait for the front one: fewer stall the workers,
        // more hold more pictures.
        let most = self.workers.as_ref().map_or(0, Workers::window);
        while let Some(front) = self.ready.front() {
            let wait = all || self.ready.len() > most;
            if !wait && !front.picture.finished() {
                return Ok(());
            }
            let Some(r) = self.ready.pop_front() else {
                return Ok(());
            };
            r.picture.wait_all();
            if self.in_place {
                self.out.clear();
            } else {
                write(&r.picture, r.crop, &mut self.out);
            }
            let [_, _, width, height] = r.crop;
            let frame = Frame {
                size: [width as u32, height as u32],
                bit_depth: r.picture.bit_depth as u8,
                data: &self.out,
                order: r.order,
                tag: r.tag,
                picture: (&r.picture, r.crop),
                stored: &r.picture,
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

    /// Adds what a picture's decoding found to the stats.
    fn take_back(&mut self, d: &Done) {
        self.stats.damaged_slices += d.found.damaged_slices;
        self.stats.concealed_blocks += d.found.concealed_blocks;
        self.tools.add(&d.tools);
        self.ledger.record(d.index, d.found);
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
        if let Some(Ok(done)) = self.workers.as_mut().map(Workers::drain) {
            done.into_iter().for_each(|d| self.take_back(&d));
        }
        let found = self.ledger.sum_before(decoded);
        self.stats = Stats {
            frames: self.stats.frames,
            damaged_slices: found.damaged_slices,
            concealed_blocks: found.concealed_blocks,
            ..stats
        };
        self.ready.clear();
    }
}

/// A picture the decoded picture buffer put out, waiting to be handed on.
#[derive(Debug)]
struct Ready {
    picture: Arc<Picture>,
    crop: Crop,
    order: i32,
    tag: Option<u64>,
    /// The stats when it was put out, but for what pictures' decoding found.
    stats: Stats,
    /// How many pictures had been begun by then.
    decoded: u64,
}
