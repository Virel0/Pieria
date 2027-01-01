//! A picture's life in the [`Decoder`]: begun with its first slice, given its slot, its slices
//! gathered with the references they predict from, then decoded as one job (on the calling
//! thread or a worker), stored and ended in the decoded picture buffer.

use std::sync::Arc;

use pieria_headers::h264::{Picture, Pps, SliceHeader, SliceKind as HeaderKind, Sps, Structure};

use super::checks::{bits_of, check_format, check_slice, crop_of, frame_budget, starts_picture};
use super::job::{Job, SliceJob};
use super::{Decoder, Sink};
use crate::error::{DecodeError, unsupported};
use crate::frame::{Frame, Keep};
use crate::output::Crop;
use crate::picture::{Motion, Planes};
use crate::sample::{Kept, Sample, at_depth};
use crate::store::{Samples, Stored, View};
use crate::transform::LevelScales;

/// The picture being decoded.
#[derive(Debug)]
pub(super) struct Pending {
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    slot: usize,
    /// Whether it is a frame or a field, and whether it is the second field of a frame whose
    /// first is in its slot.
    structure: Structure,
    second_field: bool,
    /// Its `PicOrderCnt()` as it is decoded, and its fields' counts.
    poc: i32,
    pocs: [i32; 2],
    /// Its order counts, top and bottom, as later pictures see them: after memory management
    /// operation 5, less its `PicOrderCnt()` (`tempPicOrderCnt`, 8.2.1). A field has its own in
    /// both.
    stored_pocs: [i32; 2],
    id: i32,
    reference: bool,
    /// Its slices so far.
    slices: Vec<SliceJob>,
    crop: Crop,
    scales: Box<LevelScales>,
}

impl Decoder {
    /// Takes a slice NAL unit.
    pub(super) fn slice(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some((sps, pps)) = self.sets_for(nal) else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        let Ok(header) = pieria_headers::h264::parse_slice_header(nal, &sps, &pps, &self.limits)
        else {
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        if header.redundant_pic_cnt > 0 {
            self.stats.redundant_slices += 1;
            return Ok(());
        }
        let order_type = sps.pic_order_cnt.idc();
        let new = self
            .last
            .as_ref()
            .is_none_or(|last| starts_picture(last, &header, order_type));
        if new {
            self.end_picture(sink)?;
            self.begin_picture(sps, pps, &header, sink)?;
        } else {
            check_slice(&header)?;
        }
        self.last = Some(header.clone());
        self.gather_slice(nal, header);
        Ok(())
    }

    /// Begins the picture whose first slice is `slice`, after checking the decoder decodes
    /// it; a picture the buffer refuses is left out.
    fn begin_picture(
        &mut self,
        sps: Arc<Sps>,
        pps: Arc<Pps>,
        slice: &SliceHeader,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        check_format(&sps)?;
        if pps.slice_groups.is_some() {
            return Err(unsupported(
                "H.264 slice groups (flexible macroblock ordering)",
            ));
        }
        check_slice(slice)?;
        let most = frame_budget(&sps, &self.limits)?;
        self.dpb.set_most_frames(most);
        let picture = match self.dpb.begin_picture(&sps, slice) {
            Ok(p) => p,
            Err(_) => {
                self.stats.dropped_pictures += 1;
                return Ok(());
            }
        };
        self.output(&picture.output, sink)?;
        let crop = crop_of(&sps);
        let slot = usize::from(picture.slot);
        let second = picture.second_field;
        self.prepare(&sps, slot, crop, second)?;
        self.conceal_gaps(&picture, crop)?;
        let scales = Box::new(LevelScales::new(&pps.scaling_lists(&sps)));
        // A second field joins its first field's frame: the frame keeps the first's tag and
        // number, and stays decoded.
        let first = second
            .then(|| self.stores.get(slot).cloned().flatten())
            .flatten();
        if first.is_none() {
            if let Some(t) = self.tags.get_mut(slot) {
                *t = self.tag;
            }
            if let Some(d) = self.decoded.get_mut(slot) {
                *d = false;
            }
        }
        let id = first.as_ref().map_or(self.next_id, |f| f.id);
        if first.is_none() {
            self.next_id = self.next_id.wrapping_add(1);
        }
        let order = if slice.resets_counts() {
            picture.order.after_reset()
        } else {
            picture.order
        };
        let own = order.picture();
        self.current = Some(Pending {
            sps,
            pps,
            slot,
            structure: picture.structure,
            second_field: first.is_some(),
            poc: picture.order.picture(),
            pocs: {
                let own = picture.order.picture();
                [
                    picture.order.top.unwrap_or(own),
                    picture.order.bottom.unwrap_or(own),
                ]
            },
            stored_pocs: [order.top.unwrap_or(own), order.bottom.unwrap_or(own)],
            id,
            reference: slice.nal_ref_idc != 0,
            slices: Vec::new(),
            crop,
            scales,
        });
        Ok(())
    }

    /// Readies the grey stand-in for pictures of `sps` and empties `slot` for the picture to
    /// come, unless it is a `second` field joining the first there; a change of size or of bit
    /// depth empties every slot.
    fn prepare(
        &mut self,
        sps: &Sps,
        slot: usize,
        crop: Crop,
        second: bool,
    ) -> Result<(), DecodeError> {
        let mbs_x = sps.width_in_mbs() as usize;
        let mbs_y = sps.frame_height_in_mbs() as usize;
        let bits = bits_of(sps);
        let fits = |s: &Stored| matches!(&s.samples, Samples::Frame(f) if (f.mbs_x, f.mbs_y, f.bits) == (mbs_x, mbs_y, bits));
        if !self.grey.as_ref().is_some_and(fits) {
            self.stores.iter_mut().for_each(|s| *s = None);
            let frame = Frame::of(bits, (mbs_x, mbs_y), &self.limits, None)?;
            let planes = at_depth!(bits, S => {
                Planes::new(mbs_x, mbs_y, S::of(S::GREY), &self.limits)?
            });
            frame.publish_whole((planes, Motion::new(mbs_x * mbs_y, &self.limits)?));
            self.grey = Some(Stored::frame(Arc::new(frame), -2, [0, 0], crop));
        }
        // The slot's picture goes now, as one decoder would have reused its buffers.
        if !second && let Some(s) = self.stores.get_mut(slot) {
            *s = None;
        }
        Ok(())
    }

    /// Fills each frame `picture` may refer to that was inferred for a gap in `frame_num` and
    /// not yet filled, from the last reference picture decoded, as lost pictures leave such
    /// gaps and later pictures refer to them: a copy of its samples, with no motion.
    fn conceal_gaps(&mut self, picture: &Picture, crop: Crop) -> Result<(), DecodeError> {
        for r in picture.references.iter().filter(|r| r.non_existing) {
            let slot = usize::from(r.slot);
            if self.concealed.get(slot) == Some(&Some(r.frame_num)) {
                continue;
            }
            let source = self
                .last_reference
                .and_then(|s| self.stores.get(s))
                .and_then(Option::as_ref)
                .or(self.grey.as_ref());
            let Some(source) = source.cloned() else {
                continue;
            };
            self.wait_for(&source)?;
            let view = source.view(Structure::Frame);
            let frame = at_depth!(view.bits(), S => copy_of::<S>(view, &self.limits)?);
            let own = r.order.picture();
            let pocs = [r.order.top.unwrap_or(own), r.order.bottom.unwrap_or(own)];
            let filled = Stored::frame(Arc::new(frame), self.next_id, pocs, crop);
            self.next_id = self.next_id.wrapping_add(1);
            if let Some(s) = self.stores.get_mut(slot) {
                *s = Some(filled);
            }
            if let Some(c) = self.concealed.get_mut(slot) {
                *c = Some(r.frame_num);
            }
        }
        Ok(())
    }

    /// Gathers one slice of the picture begun, if one was, with the pictures its lists name.
    fn gather_slice(&mut self, nal: &[u8], header: SliceHeader) {
        let lists = self.dpb.lists(&header).ok();
        let active = match header.kind() {
            HeaderKind::B => [
                header.num_ref_idx_l0_active_minus1,
                header.num_ref_idx_l1_active_minus1,
            ]
            .map(|n| usize::from(n) + 1),
            HeaderKind::P | HeaderKind::Sp => {
                [usize::from(header.num_ref_idx_l0_active_minus1) + 1, 0]
            }
            _ => [0, 0],
        };
        let (Some(p), Some(grey)) = (self.current.as_mut(), self.grey.as_ref()) else {
            return;
        };
        // "No reference picture" stands for the last reference picture decoded, as a frame
        // inferred for a gap does, or mid-grey before there is one: the frame, or its field of
        // the picture's parity.
        let stand_in = self
            .last_reference
            .and_then(|s| self.stores.get(s))
            .and_then(Option::as_ref)
            .unwrap_or(grey);
        let structure = p.structure;
        let mut missing = false;
        let mut refs = [Vec::new(), Vec::new()];
        for (list, (l, count)) in refs.iter_mut().zip([0, 1].into_iter().zip(active)) {
            for i in 0..count {
                let entry = lists.as_ref().and_then(|lists| {
                    let entries = if l == 0 { &lists.l0 } else { &lists.l1 };
                    entries.get(i).copied().flatten()
                });
                let found = entry.and_then(|e| {
                    let slot = usize::from(e.slot);
                    let usable = self.decoded.get(slot) == Some(&true)
                        || self.concealed.get(slot).is_some_and(Option::is_some);
                    let frame = self.stores.get(slot)?.as_ref().filter(|_| usable)?;
                    Some((frame.clone(), e.structure, e.long_term))
                });
                missing |= found.is_none();
                list.push(found.unwrap_or_else(|| (stand_in.clone(), structure, false)));
            }
        }
        self.stats.missing_references += u64::from(missing);
        p.slices.push(SliceJob {
            nal: nal.to_vec(),
            header,
            refs,
        });
    }

    /// Ends the picture being decoded, if any: has it decoded (on a worker, if there are
    /// any), stores it, and hands on what the buffer puts out.
    pub(super) fn end_picture(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(p) = self.current.take() else {
            return Ok(());
        };
        let field = p.structure != Structure::Frame;
        let mbs_x = p.sps.width_in_mbs() as usize;
        let mbs_y = p.sps.frame_height_in_mbs() as usize >> u8::from(field);
        let bits = bits_of(&p.sps);
        let shared = self.workers.is_some();
        let pool = Some(self.pool.clone());
        // Direct prediction between frames and fields reads co-located blocks of every row of
        // a macroblock (table 8-8), so pictures of a sequence that may code fields keep all.
        let keep = if !p.reference {
            Keep::Nothing
        } else if p.sps.direct_8x8_inference && p.sps.frame_mbs_only {
            Keep::Corners
        } else {
            Keep::All
        };
        let index = self.ledger.next();
        let frame = Frame::of(bits, (mbs_x, mbs_y), &self.limits, pool)?;
        let frame = Arc::new(frame.keeping(keep).placed(index));
        let conceal_from = self
            .last_reference
            .and_then(|s| self.stores.get(s))
            .and_then(Option::as_ref)
            .map(|s| (s.clone(), p.structure));
        self.store(&p, Arc::clone(&frame));
        let (slot, reference) = (p.slot, p.reference);
        let alone = p
            .slices
            .iter()
            .all(|s| s.header.kind() == HeaderKind::I && s.refs.iter().all(Vec::is_empty));
        let job = Job {
            sps: p.sps,
            pps: p.pps,
            poc: p.poc,
            pocs: p.pocs,
            structure: p.structure,
            scales: p.scales,
            slices: p.slices,
            frame: Arc::clone(&frame),
            conceal_from,
            shared,
            limits: self.limits,
            index,
            alone,
            #[cfg(test)]
            panic: self.panic_jobs,
        };
        let opened = self.ledger.open();
        debug_assert_eq!(opened, index);
        let found = match self.workers.as_mut() {
            Some(w) => w.send(job)?,
            None => Some(self.worker.run(&job, &self.pool)?),
        };
        self.take_back(found);
        self.stats.pictures += 1;
        match self.dpb.end_picture() {
            Ok(out) => {
                if let Some(d) = self.decoded.get_mut(slot) {
                    *d = true;
                }
                if reference {
                    self.last_reference = Some(slot);
                }
                self.output(&out, sink)
            }
            Err(_) => {
                self.stats.dropped_pictures += 1;
                Ok(())
            }
        }
    }

    /// Keeps picture `p`, decoded into `frame`, in its slot: a frame, or a field with the
    /// first field of its frame if it is the second.
    fn store(&mut self, p: &Pending, frame: Arc<Frame>) {
        let Some(entry) = self.stores.get_mut(p.slot) else {
            return;
        };
        let parity = match p.structure {
            Structure::Frame => {
                *entry = Some(Stored::frame(frame, p.id, p.stored_pocs, p.crop));
                if let Some(c) = self.concealed.get_mut(p.slot) {
                    *c = None;
                }
                return;
            }
            Structure::Top => 0,
            Structure::Bottom => 1,
        };
        let own = p.stored_pocs.get(parity).copied().unwrap_or(0);
        match entry {
            Some(Stored {
                samples: Samples::Fields(fields),
                pocs,
                ..
            }) if p.second_field => {
                if let (Some(f), Some(c)) = (fields.get_mut(parity), pocs.get_mut(parity)) {
                    *f = Some(frame);
                    *c = own;
                }
            }
            _ => {
                let mut fields = [None, None];
                if let Some(f) = fields.get_mut(parity) {
                    *f = Some(frame);
                }
                *entry = Some(Stored {
                    samples: Samples::Fields(fields),
                    id: p.id,
                    pocs: [own; 2],
                    crop: p.crop,
                });
            }
        }
        if let Some(c) = self.concealed.get_mut(p.slot) {
            *c = None;
        }
    }
}

impl Decoder {
    /// For tests: the picture being decoded made into a job and dropped unrun; gives its frame.
    #[cfg(test)]
    pub(crate) fn unrun_job(&mut self) -> Option<Arc<Frame>> {
        let p = self.current.take()?;
        let frame = Arc::new(Frame::new(1, 1, &self.limits, None).ok()?);
        let job = Job {
            sps: p.sps,
            pps: p.pps,
            poc: p.poc,
            pocs: p.pocs,
            structure: p.structure,
            scales: p.scales,
            slices: p.slices,
            frame: Arc::clone(&frame),
            conceal_from: None,
            shared: true,
            limits: self.limits,
            index: 0,
            alone: false,
            panic: false,
        };
        drop(job);
        Some(frame)
    }
}

/// A finished copy of `source`'s samples, a frame, once it is finished, with no motion.
fn copy_of<S: Kept>(source: View<'_>, limits: &pieria_core::Limits) -> Result<Frame, DecodeError> {
    source.wait_all();
    let (w, h) = source.size();
    let (mbs_x, mbs_y) = (w / 16, h / 16);
    let mut planes = Planes::new(mbs_x, mbs_y, S::default(), limits)?;
    let (w, cw) = (planes.width, planes.width / 2);
    let [luma, cb, cr] = S::planes_mut(&mut planes);
    for (y, line) in luma.chunks_exact_mut(w.max(1)).enumerate() {
        for (d, &s) in line.iter_mut().zip(source.luma(y)) {
            *d = s;
        }
    }
    for (comp, plane) in [cb, cr].into_iter().enumerate() {
        for (y, line) in plane.chunks_exact_mut(cw.max(1)).enumerate() {
            for (d, &s) in line.iter_mut().zip(source.chroma(comp, y)) {
                *d = s;
            }
        }
    }
    let frame = Frame::of(S::BITS, (mbs_x, mbs_y), limits, None)?;
    frame.publish_whole((planes, Motion::new(mbs_x * mbs_y, limits)?));
    Ok(frame)
}
