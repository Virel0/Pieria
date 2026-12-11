//! [`Stream`]: an H.264 stream taken a NAL unit at a time, turned into the steps a GPU decoder
//! takes.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, MOST_SLOTS, Output, Picture, Pps, SliceHeader, Sps, parse_picture, parse_sequence,
    parse_slice_header, picture_ids, slice_pps_id,
};

use super::assembly::{Assembly, check_pps, check_slice, format, starts_picture};
use super::error::unsupported;
use super::{DecodeError, PPS_IDS, SPS_IDS, Stats, Step};

/// NAL unit types (table 7-1).
const NON_IDR: u8 = 1;
const PARTITION_A: u8 = 2;
const PARTITION_C: u8 = 4;
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Types that begin a new access unit when they follow a picture's slices (7.4.1.2.3): SEI,
/// the parameter sets, access unit delimiters, end of sequence and of stream, and 14 to 18.
const ENDS_PICTURE: [u8; 11] = [6, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18];

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// An H.264 stream being decoded: its parameter sets, its decoded picture buffer and the
/// picture whose slices are being gathered. Give it each NAL unit in order, without its start
/// code, with [`Stream::push`], then call [`Stream::finish`]; each call adds the steps a GPU
/// decoder must take, in order.
///
/// A stream may start anywhere: slices before the parameter sets they name are skipped, and
/// pictures before the first IDR picture may refer to pictures that aren't there, which is
/// counted. What the GPU path doesn't decode is refused as the first picture needing it
/// begins.
#[derive(Debug)]
pub struct Stream {
    limits: Limits,
    sequences: Vec<Option<Kept<Sps>>>,
    pictures: Vec<Option<Kept<Pps>>>,
    dpb: Dpb,
    /// The last slice read, of the picture being gathered or of one being left out.
    last: Option<SliceHeader>,
    current: Option<Assembly>,
    /// The slot of the last reference picture decoded, which frames inferred for a gap are
    /// filled from.
    last_reference: Option<u8>,
    /// For each slot holding a frame inferred for a gap and filled, that frame's `frame_num`.
    concealed: [Option<u32>; MOST_SLOTS],
    /// Whether each slot's last picture was handed on to decode: one left without slices
    /// isn't put out, as its slot holds nothing of it.
    decoded: [bool; MOST_SLOTS],
    /// The tag given for the units pushed now ([`Stream::set_tag`]), the tag of the picture
    /// being gathered, and the tag of each slot's last picture.
    tag: Option<u64>,
    current_tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    stats: Stats,
}

impl Stream {
    /// A stream at its start; `limits` bound each picture's slices and the parameter sets.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            sequences: vec![None; SPS_IDS],
            pictures: vec![None; PPS_IDS],
            dpb: Dpb::new(),
            last: None,
            current: None,
            last_reference: None,
            concealed: [None; MOST_SLOTS],
            decoded: [false; MOST_SLOTS],
            tag: None,
            current_tag: None,
            tags: [None; MOST_SLOTS],
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file they
    /// came from: the pictures whose first slice they hold report it when put out
    /// ([`Step::Output`](crate::decode::Step)).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its pictures, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the next NAL unit, whole with its header byte, adding to `steps` what it lets a
    /// decoder do. Refuses a stream the GPU path doesn't decode.
    pub fn push(&mut self, nal: &[u8], steps: &mut Vec<Step>) -> Result<(), DecodeError> {
        let Some(&header) = nal.first() else {
            return Ok(());
        };
        if header & 0x80 != 0 {
            return Ok(()); // forbidden_zero_bit: not a unit H.264 defines
        }
        let kind = header & 0x1F;
        if ENDS_PICTURE.contains(&kind) {
            self.end_picture(steps);
            // These units come before a picture's first slice (7.4.1.2.3), so the next slice
            // starts a picture even if its header repeats the last one's.
            self.last = None;
        }
        match kind {
            NON_IDR | IDR => self.slice(nal, steps),
            PARTITION_A..=PARTITION_C => {
                Err(unsupported("H.264 data partitioning (Extended profile)"))
            }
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

    /// Ends the stream: decodes the last picture and puts out every picture waiting.
    pub fn finish(&mut self, steps: &mut Vec<Step>) {
        self.end_picture(steps);
        let flushed = self.dpb.flush();
        self.output(&flushed, steps);
        self.last = None;
        self.last_reference = None;
        self.concealed = [None; MOST_SLOTS];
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
        *entry = Some(Kept {
            nal: nal.to_vec(),
            set: Arc::new(sps),
        });
        for kept in &mut self.pictures {
            let Some(k) = kept
                .as_ref()
                .filter(|k| usize::from(k.set.seq_parameter_set_id) == id)
            else {
                continue;
            };
            let again = entry
                .as_ref()
                .and_then(|s| parse_picture(&k.nal, &s.set, &self.limits).ok());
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
    pub(super) fn sets_for(&self, nal: &[u8]) -> Option<(Arc<Sps>, Arc<Pps>)> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps = self
            .sequences
            .get(usize::from(pps.set.seq_parameter_set_id))?
            .as_ref()?;
        Some((Arc::clone(&sps.set), Arc::clone(&pps.set)))
    }

    fn slice(&mut self, nal: &[u8], steps: &mut Vec<Step>) -> Result<(), DecodeError> {
        let Some((sps, pps)) = self.sets_for(nal) else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        let Ok(slice) = parse_slice_header(nal, &sps, &pps, &self.limits) else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        if slice.redundant_pic_cnt > 0 {
            self.stats.redundant_slices += 1;
            return Ok(());
        }
        let order_type = sps.pic_order_cnt.idc();
        let new = self
            .last
            .as_ref()
            .is_none_or(|last| starts_picture(last, &slice, order_type));
        if new {
            self.end_picture(steps);
            self.begin_picture(sps, pps, &slice, steps)?;
        } else {
            check_slice(&slice)?;
        }
        self.last = Some(slice.clone());
        let Some(current) = self.current.as_mut() else {
            return Ok(()); // a slice of a picture the buffer refused
        };
        let lists = self.dpb.lists(&slice).ok();
        let misses = lists
            .as_ref()
            .is_none_or(|lists| current.misses_references(lists));
        if !current.add(nal, &slice, lists.unwrap_or_default(), &self.limits) {
            self.stats.skipped_slices += 1;
            return Ok(());
        }
        self.stats.missing_references += u64::from(misses);
        Ok(())
    }

    /// Begins the picture whose first slice is `slice`, after checking the GPU path decodes
    /// it; a picture the buffer refuses is left out.
    fn begin_picture(
        &mut self,
        sps: Arc<Sps>,
        pps: Arc<Pps>,
        slice: &SliceHeader,
        steps: &mut Vec<Step>,
    ) -> Result<(), DecodeError> {
        let format = format(&sps)?;
        check_pps(&pps)?;
        check_slice(slice)?;
        match self.dpb.begin_picture(&sps, slice) {
            Ok(picture) => {
                self.output(&picture.output, steps);
                self.conceal(&picture, steps);
                self.current_tag = self.tag;
                let first = slice.clone();
                self.current = Some(Assembly::new(
                    format,
                    sps,
                    pps,
                    first,
                    picture,
                    &self.limits,
                ));
            }
            Err(_) => self.stats.dropped_pictures += 1,
        }
        Ok(())
    }

    /// Hands on the picture gathered, if any, and ends it in the buffer.
    fn end_picture(&mut self, steps: &mut Vec<Step>) {
        let Some(current) = self.current.take() else {
            return;
        };
        let mut reference = None;
        let slot = current.slot();
        let job = current.job();
        if let Some(entry) = self.decoded.get_mut(usize::from(slot)) {
            *entry = job.is_some();
        }
        if let Some(entry) = self.tags.get_mut(usize::from(slot)) {
            *entry = self.current_tag;
        }
        if let Some(job) = job {
            if let Some(entry) = self.concealed.get_mut(usize::from(job.slot)) {
                *entry = None;
            }
            reference = job.picture.reference.then_some(job.slot);
            steps.push(Step::Decode(Box::new(job)));
            self.stats.pictures += 1;
        }
        match self.dpb.end_picture() {
            Ok(out) => {
                self.last_reference = reference.or(self.last_reference);
                self.output(&out, steps);
            }
            Err(_) => self.stats.dropped_pictures += 1,
        }
    }

    /// Fills each frame `picture` may refer to that was inferred for a gap and not yet filled,
    /// from the last reference picture decoded.
    fn conceal(&mut self, picture: &Picture, steps: &mut Vec<Step>) {
        let Some(from) = self.last_reference else {
            return;
        };
        for r in picture.references.iter().filter(|r| r.non_existing) {
            let Some(entry) = self.concealed.get_mut(usize::from(r.slot)) else {
                continue;
            };
            if *entry != Some(r.frame_num) {
                *entry = Some(r.frame_num);
                if r.slot != from {
                    steps.push(Step::Conceal { from, to: r.slot });
                }
            }
        }
    }
}

impl Stream {
    /// Puts out the pictures `out` names, but any whose slot holds nothing of it.
    fn output(&self, out: &[Output], steps: &mut Vec<Step>) {
        let decoded = |o: &&Output| self.decoded.get(usize::from(o.slot)) == Some(&true);
        steps.extend(out.iter().filter(decoded).map(|o| Step::Output {
            slot: o.slot,
            order: o.order.picture(),
            tag: self.tags.get(usize::from(o.slot)).copied().flatten(),
        }));
    }
}
