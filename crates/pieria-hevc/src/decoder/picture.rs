//! A picture from its first slice segment to its last: begun, its segments gathered with the
//! pictures they predict from, then handed out to be decoded ([`super::job`]) and stored.

use std::sync::Arc;

use pieria_headers::hevc::{Pps, Reference, SliceHeader, Sps};

use super::checks::supported;
use super::job::{Job, Kept, Piece, Place, Slice};
use super::{Decoder, Shared, Sink, Stored};
use crate::error::DecodeError;
use crate::finished::Picture;
use crate::inter::Weights;
use crate::layout::Layout;
use crate::picture::{Current, RefEntry, SliceInfo};
use crate::slice::Refs;
use crate::tools::Tool;
use crate::transform::Factors;

/// A picture being decoded.
#[derive(Debug)]
pub(super) struct Pending {
    pub(super) shared: Shared,
    /// The slice its next dependent segment belongs to.
    slice: Option<Arc<Slice>>,
    picture: Arc<Picture>,
    /// What stands for the pictures it refers to that aren't there.
    stand_in: Option<(Arc<Picture>, RefEntry)>,
    /// What each of its slices leaves for later pictures.
    slices: Vec<SliceInfo>,
    /// How many segments it has, and those kept for a worker.
    count: usize,
    segments: Vec<Kept>,
    slot: usize,
    tag: Option<u64>,
}

impl Pending {
    /// The header of the independent segment the slice being read starts with.
    pub(super) fn independent(&self) -> Option<&SliceHeader> {
        self.slice.as_ref().map(|s| &s.header)
    }

    /// Says a segment is lost, and with it the dependent ones after it.
    pub(super) fn lose_slice(&mut self) {
        self.slice = None;
    }
}

impl Decoder {
    /// What pictures under `sps` and `pps` share: the last picture's, if it had the same sets.
    fn share(&mut self, sps: Arc<Sps>, pps: Arc<Pps>) -> Result<Shared, DecodeError> {
        if let Some(s) = &self.shared
            && Arc::ptr_eq(&s.sps, &sps)
            && Arc::ptr_eq(&s.pps, &pps)
        {
            return Ok(s.clone());
        }
        let layout = Arc::new(Layout::new(&sps, &pps, &self.limits)?);
        let factors = pps.scaling_lists(&sps).map(|l| Arc::new(Factors::new(&l)));
        let shared = Shared {
            sps,
            pps,
            layout,
            factors,
        };
        self.shared = Some(shared.clone());
        Ok(shared)
    }

    /// Begins the picture whose first slice segment's header is `header`; a picture the
    /// buffer leaves out or refuses has its segments passed over.
    pub(super) fn begin_picture(
        &mut self,
        sps: Arc<Sps>,
        pps: Arc<Pps>,
        header: &SliceHeader,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        supported(&sps, &pps)?;
        // Before the buffer begins the picture: a layout past the limits leaves nothing begun.
        let shared = self.share(sps, pps)?;
        let begun = match self.dpb.begin_picture(&shared.sps, header) {
            Ok(Some(begun)) => begun,
            Ok(None) => {
                self.stats.skipped_pictures += 1;
                self.leaving_out = true;
                return Ok(());
            }
            Err(_) => {
                self.stats.dropped_pictures += 1;
                self.leaving_out = true;
                return Ok(());
            }
        };
        self.output(&begun.output, sink)?;
        let depth = u32::from(shared.sps.bit_depth_luma_minus8) + 8;
        let slot = usize::from(begun.slot);
        // What decoding the picture allocates is checked here, on the calling thread, so a
        // picture too large is refused at the same point however many threads decode.
        let picture = Current::check(&shared.layout, depth, &self.limits).and_then(|()| {
            Picture::new(&shared.layout, depth, begun.poc, &self.limits, &self.pool)
        });
        let picture = picture.map(Arc::new).and_then(|picture| {
            if self.workers.is_none() {
                let last = self.last.as_deref();
                self.worker.begin(&shared, &picture, last, &self.limits)?;
            }
            Ok(picture)
        });
        let picture = match picture {
            Ok(picture) => picture,
            Err(e) => {
                // The buffer has begun the picture: end it there, with nothing in its slot.
                self.unfill(slot);
                let _ = self.dpb.end_picture();
                return Err(e.into());
            }
        };
        // Pictures 8.3.3 makes up for references the stream doesn't hold are grey.
        for r in begun.references.iter().filter(|r| r.generated) {
            let at = usize::from(r.slot);
            let grey = self.grey(&shared.layout, depth);
            if let (Some(store), Some(picture)) = (self.stores.get_mut(at), grey) {
                *store = Some(Stored {
                    picture,
                    poc: r.poc,
                });
            }
            if let Some(d) = self.decoded.get_mut(at) {
                *d = false;
            }
        }
        if depth > 8 {
            self.tools.hit(Tool::TenBit);
        }
        self.current = Some(Pending {
            shared,
            slice: None,
            stand_in: self.stand_in(&begun.references, &picture),
            picture,
            slices: Vec::new(),
            count: 0,
            segments: Vec::new(),
            slot,
            tag: self.tag,
        });
        Ok(())
    }

    /// What stands for the pictures `picture` refers to that aren't there: of `references`, the
    /// decoded one nearest it in output order, the earlier of two as near; with none, the last
    /// picture decoded.
    fn stand_in(
        &self,
        references: &[Reference],
        picture: &Picture,
    ) -> Option<(Arc<Picture>, RefEntry)> {
        let nearest = references
            .iter()
            .filter(|r| !r.generated)
            .filter_map(|r| {
                let stored = self.stores.get(usize::from(r.slot))?.as_ref()?;
                stored.picture.is_like(picture).then_some((stored, r))
            })
            .min_by_key(|(_, r)| (r.poc.abs_diff(picture.poc), r.poc));
        if let Some((stored, r)) = nearest {
            let described = RefEntry {
                poc: r.poc,
                long_term: r.long_term,
                slot: r.slot,
            };
            return Some((Arc::clone(&stored.picture), described));
        }
        let last = self.last.as_ref().filter(|l| l.is_like(picture))?;
        let described = RefEntry {
            poc: last.poc,
            long_term: false,
            slot: u8::MAX,
        };
        Some((Arc::clone(last), described))
    }

    /// Empties `slot`, whose picture never came to be.
    fn unfill(&mut self, slot: usize) {
        if let (Some(s), Some(d)) = (self.stores.get_mut(slot), self.decoded.get_mut(slot)) {
            *s = None;
            *d = false;
        }
    }

    /// Takes the slice segment in `nal`, whose header is `header`, into the picture begun:
    /// decodes it, or keeps it for the worker the picture goes to.
    pub(super) fn take_segment(&mut self, nal: &[u8], header: SliceHeader) {
        let Some(mut current) = self.current.take() else {
            return;
        };
        if !self.gather(&mut current, nal, header) {
            self.stats.skipped_slices += 1;
        }
        self.current = Some(current);
    }

    /// Adds a segment to `current`; false if it is left out.
    fn gather(&mut self, current: &mut Pending, nal: &[u8], header: SliceHeader) -> bool {
        let dependent = header.dependent_slice_segment;
        let place = Place {
            start: usize::try_from(header.header_bits / 8).unwrap_or(usize::MAX),
            dependent,
            address: header.slice_segment_address,
        };
        let refs = if dependent {
            None
        } else {
            let refs = self.references(current, &header);
            if refs.is_none() {
                current.slice = None;
                return false;
            }
            refs
        };
        // A picture has at most a segment for each coding tree block: more only repeat blocks
        // already decoded, and are left out so that what a picture keeps stays bounded.
        if current.count > current.shared.layout.ctbs() {
            return false;
        }
        if let Some(refs) = refs {
            let info = SliceInfo {
                refs: refs.entries,
                beta_offset: i32::from(header.slice_beta_offset_div2),
                tc_offset: i32::from(header.slice_tc_offset_div2),
                filter_across: header.slice_loop_filter_across_slices_enabled,
            };
            // What only told its references and weights goes: these lists may take many times
            // the bits that sent them, and decoding reads none.
            let header = SliceHeader {
                entry_point_offset_minus1: Vec::new(),
                pred_weight_table: None,
                list_entry_l0: None,
                list_entry_l1: None,
                short_term_ref_pic_set: None,
                long_term: Vec::new(),
                ..header
            };
            current.slices.push(info.clone());
            current.slice = Some(Arc::new(Slice { header, refs, info }));
        } else if let Some(slice) = &current.slice {
            // It predicts from what its slice does.
            self.stats.missing_references += u64::from(slice.refs.missing);
        }
        let Some(slice) = &current.slice else {
            return false;
        };
        current.count += 1;
        if self.workers.is_some() {
            current.segments.push(Kept {
                slice: Arc::clone(slice),
                nal: nal.to_vec(),
                place,
            });
        } else {
            self.worker
                .segment(&current.shared, Piece { slice, nal, place });
        }
        true
    }

    /// The pictures the slice whose header is `header` predicts from; None if its lists
    /// can't be made. `current`'s stand-in takes the place of a picture that isn't there.
    fn references(&mut self, current: &Pending, header: &SliceHeader) -> Option<Refs> {
        let lists = self.dpb.lists(header).ok()?;
        let layout = &current.shared.layout;
        let depth = current.picture.bit_depth;
        let poc = current.picture.poc;
        let mut refs = Refs {
            no_backward: true,
            ..Refs::default()
        };
        let mut missing = false;
        for (list, entries) in [&lists.l0, &lists.l1].into_iter().enumerate() {
            for (i, entry) in entries.iter().take(16).enumerate() {
                let stored = entry.and_then(|e| {
                    let s = self.stores.get(usize::from(e.slot))?.as_ref()?;
                    s.picture
                        .fits(layout.width, layout.height, depth)
                        .then(|| (s.clone(), e))
                });
                let (picture, described) = match stored {
                    Some((s, e)) => {
                        let described = RefEntry {
                            poc: s.poc,
                            long_term: e.long_term,
                            slot: e.slot,
                        };
                        refs.no_backward &= s.poc <= poc;
                        (s.picture, described)
                    }
                    None => {
                        missing = true;
                        let (picture, described) = current.stand_in.clone()?;
                        refs.no_backward &= described.poc <= poc;
                        (picture, described)
                    }
                };
                refs.lists.get_mut(list)?.push(picture);
                *refs.entries.get_mut(list)?.get_mut(i)? = described;
            }
        }
        self.stats.missing_references += u64::from(missing);
        if header.slice_temporal_mvp_enabled {
            let list = usize::from(!header.collocated_from_l0);
            let at = usize::from(header.collocated_ref_idx);
            refs.col = refs.lists.get(list).and_then(|l| l.get(at)).cloned();
        }
        refs.missing = missing;
        refs.weights = header
            .pred_weight_table
            .as_ref()
            .map(|t| Weights::new(t, depth));
        Some(refs)
    }

    /// The grey picture for the references 8.3.3 makes up for pictures of `layout`'s size.
    fn grey(&mut self, layout: &Layout, depth: u32) -> Option<Arc<Picture>> {
        if let Some(g) = &self.grey
            && g.fits(layout.width, layout.height, depth)
        {
            return Some(Arc::clone(g));
        }
        let grey = Arc::new(Picture::grey(layout, depth, 0, &self.limits).ok()?);
        self.grey = Some(Arc::clone(&grey));
        Some(grey)
    }

    /// The work of decoding `current`, all its segments gathered.
    fn job(&mut self, current: Pending) -> Job {
        Job {
            shared: current.shared,
            segments: current.segments,
            picture: current.picture,
            last: self.last.take(),
            limits: self.limits,
            index: self.ledger.open(),
            #[cfg(test)]
            panic: self.panic_jobs,
        }
    }

    /// Ends the picture whose segments came, if any: finishes it, or hands it to the workers,
    /// stores it and hands on what the buffer puts out.
    pub(super) fn end_picture(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.leaving_out = false;
        let Some(mut current) = self.current.take() else {
            return Ok(());
        };
        let (slot, tag) = (current.slot, current.tag);
        let picture = Arc::clone(&current.picture);
        // Known before the picture is with a worker, so before another picture reads it.
        let _ = picture.slices.set(std::mem::take(&mut current.slices));
        let layout = Arc::clone(&current.shared.layout);
        let window = current.shared.sps.conformance_window.unwrap_or([0; 4]);
        if self.workers.is_some() {
            let job = self.job(current);
            let done = self
                .workers
                .as_mut()
                .map_or(Ok(Vec::new()), |w| w.send(job))?;
            done.iter().for_each(|d| self.take_back(d));
        } else {
            let index = self.ledger.open();
            let last = self.last.as_deref();
            let done = self.worker.end(&current.shared, last, index);
            self.take_back(&done);
        }
        let [left, right, top, bottom] = window.map(|v| v as usize * 2);
        let crop = [
            left,
            top,
            layout.width.saturating_sub(left + right),
            layout.height.saturating_sub(top + bottom),
        ];
        if window != [0; 4] {
            self.tools.hit(Tool::Cropped);
        }
        if let (Some(s), Some(d), Some(c), Some(t)) = (
            self.stores.get_mut(slot),
            self.decoded.get_mut(slot),
            self.crops.get_mut(slot),
            self.tags.get_mut(slot),
        ) {
            *s = Some(Stored {
                poc: picture.poc,
                picture: Arc::clone(&picture),
            });
            *d = true;
            *c = crop;
            *t = tag;
        }
        self.last = Some(picture);
        self.stats.pictures += 1;
        match self.dpb.end_picture() {
            Ok(out) => self.output(&out, sink),
            Err(_) => {
                self.stats.dropped_pictures += 1;
                self.unfill(slot);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests;
