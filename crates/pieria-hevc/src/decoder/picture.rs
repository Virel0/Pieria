//! A picture's decoding: begun with its first slice segment, each segment decoded into it,
//! then what no segment decoded concealed, the loop filters run, and the picture stored.

use std::sync::Arc;

use pieria_headers::hevc::{Pps, SliceHeader, Sps};
use pieria_headers::nal::rbsp;

use super::checks::supported;
use super::{Decoder, Shared, Sink};
use crate::error::DecodeError;
use crate::inter::Weights;
use crate::layout::Layout;
use crate::picture::{Current, NO_SLICE, Picture, RefEntry, SliceInfo};
use crate::rows::Filters;
use crate::slice::{self, Carried, Refs, Segment};
use crate::tools::Tool;
use crate::transform::Factors;

/// A picture being decoded.
#[derive(Debug)]
pub(super) struct Pending {
    pub(super) shared: Shared,
    /// The header of the independent segment the slice being decoded starts with.
    pub(super) independent: Option<SliceHeader>,
    picture: Current,
    carried: Carried,
    slot: usize,
    poc: i32,
    tag: Option<u64>,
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
        let mut picture = std::mem::take(&mut self.room);
        let (w, h) = (shared.layout.width, shared.layout.height);
        // Lost blocks show the last picture's samples, or what theirs were before decoding.
        let grey = self.last.as_ref().is_none_or(|p| !p.fits(w, h, depth));
        if let Err(e) = picture.begin(&shared.layout, depth, &self.limits, grey, &self.pool) {
            // The buffer has begun the picture: end it there, with nothing in its slot.
            self.unfill(slot);
            let _ = self.dpb.end_picture();
            return Err(e.into());
        }
        // Pictures 8.3.3 makes up for references the stream doesn't hold are grey.
        for r in begun.references.iter().filter(|r| r.generated) {
            let at = usize::from(r.slot);
            let grey = Picture::grey(&shared.layout, depth, &self.limits).map(|mut g| {
                g.poc = r.poc;
                Arc::new(g)
            });
            if let (Some(store), Ok(grey)) = (self.stores.get_mut(at), grey) {
                *store = Some(grey);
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
            independent: None,
            picture,
            carried: Carried::default(),
            slot,
            poc: begun.poc,
            tag: self.tag,
        });
        Ok(())
    }

    /// Empties `slot`, whose picture never came to be.
    fn unfill(&mut self, slot: usize) {
        if let (Some(s), Some(d)) = (self.stores.get_mut(slot), self.decoded.get_mut(slot)) {
            *s = None;
            *d = false;
        }
    }

    /// Decodes the slice segment in `nal`, whose header is `header`, into the picture begun.
    pub(super) fn decode_segment(&mut self, nal: &[u8], header: SliceHeader) {
        let Some(mut current) = self.current.take() else {
            return;
        };
        let Some(refs) = self.references(&current, &header) else {
            self.stats.skipped_slices += 1;
            if !header.dependent_slice_segment {
                current.independent = None;
            }
            self.current = Some(current);
            return;
        };
        // A picture has at most a slice for each coding tree block: more only repeat blocks
        // already decoded, and are left out so that what a picture keeps stays bounded.
        if current.picture.slices.len() > current.shared.layout.ctbs() {
            self.stats.skipped_slices += 1;
            self.current = Some(current);
            return;
        }
        if !header.dependent_slice_segment {
            current.carried.slice_index = current.picture.slices.len() as u32;
            current.picture.slices.push(SliceInfo {
                refs: refs.entries,
                beta_offset: i32::from(header.slice_beta_offset_div2),
                tc_offset: i32::from(header.slice_tc_offset_div2),
                filter_across: header.slice_loop_filter_across_slices_enabled,
            });
        }
        let data = rbsp(nal.get(2..).unwrap_or_default());
        let start = usize::try_from(header.header_bits / 8).unwrap_or(usize::MAX);
        let data = data.get(start.saturating_sub(2)..).unwrap_or_default();
        let shared = &current.shared;
        let segment = Segment {
            sps: &shared.sps,
            pps: &shared.pps,
            header: &header,
            layout: &shared.layout,
            refs: &refs,
            factors: shared.factors.as_deref(),
            poc: current.poc,
        };
        let done = slice::decode(
            segment,
            data,
            &mut current.picture,
            &mut current.carried,
            &mut self.scratch,
            &mut self.tools,
        );
        if done.is_err() {
            self.stats.damaged_slices += 1;
            current.carried.ended = None;
        }
        if !header.dependent_slice_segment {
            current.independent = Some(header);
        }
        self.current = Some(current);
    }

    /// The pictures the slice whose header is `header` predicts from; None if its lists
    /// can't be made. A picture that isn't there is stood for by a grey one.
    fn references(&mut self, current: &Pending, header: &SliceHeader) -> Option<Refs> {
        let lists = self.dpb.lists(header).ok()?;
        let layout = &current.shared.layout;
        let depth = current.picture.bit_depth;
        let mut refs = Refs::default();
        let mut missing = false;
        for (list, entries) in [&lists.l0, &lists.l1].into_iter().enumerate() {
            for (i, entry) in entries.iter().take(16).enumerate() {
                let stored = entry.and_then(|e| {
                    let p = self.stores.get(usize::from(e.slot))?.as_ref()?;
                    p.fits(layout.width, layout.height, depth)
                        .then(|| (Arc::clone(p), e))
                });
                let (picture, described) = match stored {
                    Some((p, e)) => {
                        let described = RefEntry {
                            poc: p.poc,
                            long_term: e.long_term,
                            slot: e.slot,
                        };
                        (p, described)
                    }
                    None => {
                        missing = true;
                        let described = RefEntry {
                            poc: current.poc,
                            long_term: false,
                            slot: u8::MAX,
                        };
                        (self.grey(layout, depth)?, described)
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
        refs.no_backward = refs.lists.iter().flatten().all(|p| p.poc <= current.poc);
        refs.weights = header
            .pred_weight_table
            .as_ref()
            .map(|t| Weights::new(t, depth));
        Some(refs)
    }

    /// The grey picture standing for missing references of pictures of `layout`'s size.
    fn grey(&mut self, layout: &Layout, depth: u32) -> Option<Arc<Picture>> {
        if let Some(g) = &self.grey
            && g.fits(layout.width, layout.height, depth)
        {
            return Some(Arc::clone(g));
        }
        let grey = Arc::new(Picture::grey(layout, depth, &self.limits).ok()?);
        self.grey = Some(Arc::clone(&grey));
        Some(grey)
    }

    /// Ends the picture being decoded, if any: conceals what no segment decoded, runs the
    /// loop filters, stores it and hands on what the buffer puts out.
    pub(super) fn end_picture(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.leaving_out = false;
        let Some(mut current) = self.current.take() else {
            return Ok(());
        };
        let shared = current.shared;
        let layout = &*shared.layout;
        let picture = &mut current.picture;
        picture.cover(layout.height);
        self.stats.concealed_blocks += conceal(picture, layout, self.last.as_deref());
        picture.rows.count_all();
        Filters {
            lay: layout,
            sps: &shared.sps,
            pps: &shared.pps,
            tools: &mut self.tools,
        }
        .run(picture);
        let picture = Arc::new(picture.finish(layout, current.poc, &self.pool));
        self.room = current.picture;
        let slot = current.slot;
        let window = shared.sps.conformance_window.unwrap_or([0; 4]);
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
            *s = Some(Arc::clone(&picture));
            *d = true;
            *c = crop;
            *t = current.tag;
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

/// Fills the coding tree blocks of `pic` that no slice segment decoded with the samples at
/// their place in `from`, the last picture decoded, if it has the same size; else they stay
/// grey. Gives how many there were.
fn conceal(pic: &mut Current, layout: &Layout, from: Option<&Picture>) -> u64 {
    let mut count = 0;
    let depth = pic.bit_depth;
    let from = from.filter(|p| p.fits(layout.width, layout.height, depth));
    for rs in 0..layout.ctbs() {
        if pic.ctb_slice.get(rs) != Some(&NO_SLICE) {
            continue;
        }
        count += 1;
        let Some(from) = from else {
            continue;
        };
        let size = 1usize << layout.ctb_log2;
        let (x, y) = (
            (rs % layout.ctbs_wide) * size,
            (rs / layout.ctbs_wide) * size,
        );
        for (c, (to, src)) in pic.planes.iter_mut().zip(&from.planes).enumerate() {
            let sub = usize::from(c > 0);
            let (px, py, n) = (x >> sub, y >> sub, size >> sub);
            let w = n.min(to.width.saturating_sub(px));
            for line in py..(py + n).min(to.height) {
                let at = to.at(px, line);
                to.samples.copy(at, &src.samples, src.at(px, line), w);
            }
        }
    }
    count
}

#[cfg(test)]
mod tests;
