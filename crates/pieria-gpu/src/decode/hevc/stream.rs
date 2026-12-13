//! [`Stream`]: an H.265 stream taken a NAL unit at a time, turned into the steps a GPU decoder
//! takes.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::hevc::{
    Dpb, MOST_SLOTS, NalHeader, Output, Pps, RefLists, SliceHeader, Sps, Vps, nal_header,
    parse_picture, parse_sequence, parse_slice_header, parse_video, picture_ids, slice_pps_id,
};

use super::assembly::{Assembly, check_pps, format};
use super::{HevcStep, PPS_IDS, SPS_IDS, VPS_IDS};
use crate::decode::{DecodeError, Stats, Step};

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// The sets a picture is decoded under.
type Sets = (Arc<Vps>, Arc<Sps>, Arc<Pps>);

/// An H.265 stream being decoded: its parameter sets, its decoded picture buffer and the
/// picture whose slice segments are being gathered. Give it each NAL unit in order, without
/// its start code, with [`Stream::push`], then call [`Stream::finish`]; each call adds the
/// steps a GPU decoder must take, in order.
///
/// A stream may start anywhere: segments before the parameter sets they name are skipped, and
/// so are the pictures H.265 leaves out where decoding starts (before the first IRAP picture,
/// and the RASL pictures of one that starts a sequence). Only the base layer is decoded. What
/// the GPU path doesn't decode is refused as the first picture needing it begins.
#[derive(Debug)]
pub struct Stream {
    limits: Limits,
    videos: Vec<Option<Kept<Vps>>>,
    sequences: Vec<Option<Kept<Sps>>>,
    pictures: Vec<Option<Kept<Pps>>>,
    dpb: Dpb,
    current: Option<Assembly>,
    /// Whether the picture whose segments come is being left out: they are passed over
    /// without being counted.
    leaving_out: bool,
    /// Whether each slot's last picture was handed on to decode: one left without segments
    /// isn't put out or referred to, as its slot holds nothing of it.
    decoded: [bool; MOST_SLOTS],
    /// The tag given for the units pushed now ([`Stream::set_tag`]), the tag of the picture
    /// being gathered, and the tag of each slot's last picture.
    tag: Option<u64>,
    current_tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    /// Whether each slot's last picture was put out, and the tags of pictures that never will
    /// be ([`Stream::take_unshown`]).
    #[cfg(feature = "dolby-vision-5")]
    shown: [bool; MOST_SLOTS],
    #[cfg(feature = "dolby-vision-5")]
    unshown: Vec<Option<u64>>,
    /// Whether anyone takes those tags ([`Stream::report_unshown`]); nothing is kept unless so.
    #[cfg(feature = "dolby-vision-5")]
    reporting: bool,
    stats: Stats,
}

impl Stream {
    /// A stream at its start; `limits` bound each picture's segments and the parameter sets.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            videos: vec![None; VPS_IDS],
            sequences: vec![None; SPS_IDS],
            pictures: vec![None; PPS_IDS],
            dpb: Dpb::new(),
            current: None,
            leaving_out: false,
            decoded: [false; MOST_SLOTS],
            tag: None,
            current_tag: None,
            tags: [None; MOST_SLOTS],
            #[cfg(feature = "dolby-vision-5")]
            shown: [false; MOST_SLOTS],
            #[cfg(feature = "dolby-vision-5")]
            unshown: Vec::new(),
            #[cfg(feature = "dolby-vision-5")]
            reporting: false,
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file they
    /// came from: the pictures whose first segment they hold report it when put out
    /// ([`Step::Output`](crate::decode::Step)).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its pictures, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the next NAL unit, whole with its two-byte header, adding to `steps` what it lets
    /// a decoder do. Refuses a stream the GPU path doesn't decode.
    pub fn push(&mut self, nal: &[u8], steps: &mut Vec<HevcStep>) -> Result<(), DecodeError> {
        let Ok(header) = nal_header(nal) else {
            return Ok(());
        };
        if header.nuh_layer_id != 0 {
            return Ok(());
        }
        match header.nal_unit_type {
            NalHeader::VPS => self.video(nal),
            NalHeader::SPS => self.sequence(nal),
            NalHeader::PPS => self.picture_set(nal),
            NalHeader::EOS | NalHeader::EOB => {
                self.end_picture(steps);
                self.dpb.end_of_sequence();
            }
            _ if header.is_slice() => return self.segment(nal, steps),
            _ => {}
        }
        Ok(())
    }

    /// Ends the stream: decodes the last picture and puts out every picture waiting.
    pub fn finish(&mut self, steps: &mut Vec<HevcStep>) {
        self.end_picture(steps);
        let flushed = self.dpb.flush();
        self.output(&flushed, steps);
        #[cfg(feature = "dolby-vision-5")]
        for slot in 0..MOST_SLOTS {
            self.reuse(u8::try_from(slot).unwrap_or(u8::MAX));
        }
    }

    /// Has the stream keep, from now on, the tags of the pictures that won't be put out, for
    /// [`Stream::take_unshown`], or not. It keeps none until asked, so a caller that never asks
    /// holds nothing.
    #[cfg(feature = "dolby-vision-5")]
    pub fn report_unshown(&mut self, on: bool) {
        self.reporting = on;
    }

    /// The tags of the pictures that won't be put out, since the last call: those whose first
    /// segment is passed over (no parameter sets, an unreadable header), those skipped or
    /// dropped, and those whose slot went to another picture, or the stream ended, before they
    /// were put out (`pic_output_flag` 0, a sequence start dropping them unseen, or no
    /// samples). Each picture's tag comes here or in a [`Step::Output`], once.
    #[cfg(feature = "dolby-vision-5")]
    pub fn take_unshown(&mut self) -> Vec<Option<u64>> {
        std::mem::take(&mut self.unshown)
    }

    /// Keeps `tag` as a picture's that won't be put out, where asked to.
    #[cfg(feature = "dolby-vision-5")]
    fn note_unshown(&mut self, tag: Option<u64>) {
        if self.reporting {
            self.unshown.push(tag);
        }
    }

    /// Notes that slot `slot`'s picture is gone: unshown, if it was never put out.
    #[cfg(feature = "dolby-vision-5")]
    fn reuse(&mut self, slot: u8) {
        let at = usize::from(slot);
        if let (Some(tag), Some(shown)) = (self.tags.get_mut(at), self.shown.get_mut(at)) {
            let gone = tag.take().filter(|_| !*shown);
            *shown = false;
            if gone.is_some() {
                self.note_unshown(gone);
            }
        }
    }

    fn video(&mut self, nal: &[u8]) {
        let Ok(vps) = parse_video(nal, &self.limits) else {
            return;
        };
        if let Some(entry) = self
            .videos
            .get_mut(usize::from(vps.vps_video_parameter_set_id))
            && entry.as_ref().is_none_or(|k| k.nal != nal)
        {
            *entry = Some(Kept {
                nal: nal.to_vec(),
                set: Arc::new(vps),
            });
        }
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
    pub(super) fn sets_for(&self, nal: &[u8]) -> Option<Sets> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps_id = pps.set.pps_seq_parameter_set_id;
        let sps = self.sequences.get(usize::from(sps_id))?.as_ref()?;
        let vps_id = sps.set.sps_video_parameter_set_id;
        let vps = self.videos.get(usize::from(vps_id))?.as_ref()?;
        Some((
            Arc::clone(&vps.set),
            Arc::clone(&sps.set),
            Arc::clone(&pps.set),
        ))
    }

    fn segment(&mut self, nal: &[u8], steps: &mut Vec<HevcStep>) -> Result<(), DecodeError> {
        // first_slice_segment_in_pic_flag, the payload's first bit.
        let first = nal.get(2).is_some_and(|b| b & 0x80 != 0);
        if first {
            self.end_picture(steps);
            let Some(sets) = self.sets_for(nal) else {
                self.stats.skipped_slices += 1;
                #[cfg(feature = "dolby-vision-5")]
                self.note_unshown(self.tag);
                return Ok(());
            };
            let Ok(slice) = parse_slice_header(nal, &sets.1, &sets.2, None, &self.limits) else {
                self.stats.skipped_slices += 1;
                #[cfg(feature = "dolby-vision-5")]
                self.note_unshown(self.tag);
                return Ok(());
            };
            self.begin_picture(sets, &slice, steps)?;
            let added = self.add(nal, &slice);
            if let Some(current) = self.current.as_mut() {
                current.independent = added.then_some(slice);
            }
            return Ok(());
        }
        let Some(current) = self.current.as_mut() else {
            if !self.leaving_out {
                self.stats.skipped_slices += 1;
            }
            return Ok(());
        };
        // Every segment of a picture names the picture's sets (7.4.7.1), as the parse checks. A
        // dependent segment continues the segment before it, so once one is left out the
        // dependent ones after it are too, until an independent segment is added: there's no
        // independent header to read them under.
        let (sps, pps) = current.sets();
        let independent = current.independent.as_ref();
        let Ok(slice) = parse_slice_header(nal, sps, pps, independent, &self.limits) else {
            current.independent = None;
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        let added = self.add(nal, &slice);
        if let Some(current) = self.current.as_mut() {
            if !slice.dependent_slice_segment {
                current.independent = added.then_some(slice);
            } else if !added {
                current.independent = None;
            }
        }
        Ok(())
    }

    /// Begins the picture whose first segment is `slice`, after checking the GPU path decodes
    /// it; a picture the buffer leaves out or refuses has its segments passed over.
    fn begin_picture(
        &mut self,
        sets: Sets,
        slice: &SliceHeader,
        steps: &mut Vec<HevcStep>,
    ) -> Result<(), DecodeError> {
        let format = format(&sets.1)?;
        check_pps(&sets.2)?;
        match self.dpb.begin_picture(&sets.1, slice) {
            Ok(Some(picture)) => {
                self.output(&picture.output, steps);
                #[cfg(feature = "dolby-vision-5")]
                self.reuse(picture.slot);
                self.current_tag = self.tag;
                let first = slice.clone();
                self.current = Some(Assembly::new(format, sets, first, picture, &self.limits));
            }
            Ok(None) => {
                self.stats.skipped_pictures += 1;
                self.leaving_out = true;
                #[cfg(feature = "dolby-vision-5")]
                self.note_unshown(self.tag);
            }
            Err(_) => {
                self.stats.dropped_pictures += 1;
                self.leaving_out = true;
                #[cfg(feature = "dolby-vision-5")]
                self.note_unshown(self.tag);
            }
        }
        Ok(())
    }

    /// Adds a segment of the picture being gathered, once its lists check out: a segment whose
    /// lists name entries past its set (which a driver would read past its arrays for) is left
    /// out. Says whether it was added.
    fn add(&mut self, nal: &[u8], slice: &SliceHeader) -> bool {
        let Some(current) = self.current.as_ref() else {
            return false;
        };
        let Ok(lists) = self.dpb.lists(slice) else {
            self.stats.skipped_slices += 1;
            return false;
        };
        let misses = self.misses_references(current, &lists);
        self.stats.missing_references += u64::from(misses);
        let added = self
            .current
            .as_mut()
            .is_some_and(|c| c.add(nal, slice, lists, &self.limits));
        if !added {
            self.stats.skipped_slices += 1;
        }
        added
    }

    /// Whether a segment's lists name a picture that isn't there, or has no samples.
    fn misses_references(&self, current: &Assembly, lists: &RefLists) -> bool {
        lists.l0.iter().chain(&lists.l1).any(|entry| match entry {
            None => true,
            Some(e) => !current.filled(e.slot, &self.decoded),
        })
    }

    /// Hands on the picture gathered, if any, and ends it in the buffer.
    fn end_picture(&mut self, steps: &mut Vec<HevcStep>) {
        self.leaving_out = false;
        let Some(current) = self.current.take() else {
            return;
        };
        let slot = current.slot();
        let job = current.job(&self.decoded);
        if let Some(entry) = self.decoded.get_mut(usize::from(slot)) {
            *entry = job.is_some();
        }
        if let Some(entry) = self.tags.get_mut(usize::from(slot)) {
            *entry = self.current_tag;
        }
        match job {
            Some(job) => {
                steps.push(Step::Decode(Box::new(job)));
                self.stats.pictures += 1;
            }
            None => self.stats.dropped_pictures += 1,
        }
        match self.dpb.end_picture() {
            Ok(out) => self.output(&out, steps),
            Err(_) => self.stats.dropped_pictures += 1,
        }
    }

    /// Puts out the pictures `out` names, but any whose slot holds nothing of it.
    fn output(&mut self, out: &[Output], steps: &mut Vec<HevcStep>) {
        #[cfg(feature = "dolby-vision-5")]
        for o in out {
            if self.decoded.get(usize::from(o.slot)) == Some(&true)
                && let Some(shown) = self.shown.get_mut(usize::from(o.slot))
            {
                *shown = true;
            }
        }
        let decoded = |o: &&Output| self.decoded.get(usize::from(o.slot)) == Some(&true);
        steps.extend(out.iter().filter(decoded).map(|o| Step::Output {
            slot: o.slot,
            order: o.poc,
            tag: self.tags.get(usize::from(o.slot)).copied().flatten(),
        }));
    }
}
