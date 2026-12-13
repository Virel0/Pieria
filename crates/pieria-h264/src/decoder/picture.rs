//! A picture's life in the [`Decoder`]: begun with its first slice, given its slot, its slices
//! gathered with the references they predict from, then decoded as one job (on the calling
//! thread or a worker), stored and ended in the decoded picture buffer.

use std::sync::Arc;

use pieria_headers::h264::{Picture, Pps, SliceHeader, SliceKind as HeaderKind, Sps};

use super::checks::{
    check_contexts, check_format, check_slice, crop_of, frame_budget, starts_picture,
};
use super::job::{Job, SliceJob};
use super::{Decoder, Sink};
use crate::error::{DecodeError, unsupported};
use crate::frame::{Frame, Keep};
use crate::output::Crop;
use crate::picture::{Motion, Planes};
use crate::store::Stored;
use crate::transform::LevelScales;

/// The picture being decoded.
#[derive(Debug)]
pub(super) struct Pending {
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    slot: usize,
    /// Its `PicOrderCnt()` as it is decoded.
    poc: i32,
    /// Its `PicOrderCnt()` as later pictures see it: after memory management operation 5, less
    /// itself (`tempPicOrderCnt`, 8.2.1), so 0 for a frame.
    stored_poc: i32,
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
        check_contexts(&pps, &header)?;
        let new = self
            .last
            .as_ref()
            .is_none_or(|last| starts_picture(last, &header, order_type));
        if new {
            self.end_picture(sink)?;
            self.begin_picture(sps, pps, &header, sink)?;
        } else {
            check_slice(&sps, &header)?;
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
        check_slice(&sps, slice)?;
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
        self.prepare(&sps, slot, crop)?;
        self.conceal_gaps(&picture, crop)?;
        let scales = Box::new(LevelScales::new(&pps.scaling_lists(&sps)));
        if let Some(t) = self.tags.get_mut(slot) {
            *t = self.tag;
        }
        if let Some(d) = self.decoded.get_mut(slot) {
            *d = false;
        }
        self.current = Some(Pending {
            sps,
            pps,
            slot,
            poc: picture.order.picture(),
            stored_poc: if slice.resets_counts() {
                picture.order.after_reset().picture()
            } else {
                picture.order.picture()
            },
            id: self.next_id,
            reference: slice.nal_ref_idc != 0,
            slices: Vec::new(),
            crop,
            scales,
        });
        self.next_id = self.next_id.wrapping_add(1);
        Ok(())
    }

    /// Readies the grey stand-in for pictures of `sps` and empties `slot` for the picture to
    /// come; a change of size empties every slot.
    fn prepare(&mut self, sps: &Sps, slot: usize, crop: Crop) -> Result<(), DecodeError> {
        let mbs_x = sps.width_in_mbs() as usize;
        let mbs_y = sps.frame_height_in_mbs() as usize;
        let fits = |s: &Stored| s.frame.mbs_x == mbs_x && s.frame.mbs_y == mbs_y;
        if !self.grey.as_ref().is_some_and(fits) {
            self.stores.iter_mut().for_each(|s| *s = None);
            let frame = Frame::new(mbs_x, mbs_y, &self.limits, None)?;
            frame.publish_whole((
                Planes::new(mbs_x, mbs_y, 128, &self.limits)?,
                Motion::new(mbs_x * mbs_y, &self.limits)?,
            ));
            self.grey = Some(Stored {
                frame: Arc::new(frame),
                id: -2,
                poc: 0,
                crop,
            });
        }
        // The slot's picture goes now, as one decoder would have reused its buffers.
        if let Some(s) = self.stores.get_mut(slot) {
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
            let Some(source) = source else { continue };
            let frame = copy_of(&source.frame, &self.limits)?;
            let filled = Stored {
                frame: Arc::new(frame),
                id: self.next_id,
                poc: r.order.picture(),
                crop,
            };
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
        // inferred for a gap does, or mid-grey before there is one.
        let stand_in = self
            .last_reference
            .and_then(|s| self.stores.get(s))
            .and_then(Option::as_ref)
            .unwrap_or(grey);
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
                    Some((frame.clone(), e.long_term))
                });
                missing |= found.is_none();
                list.push(found.unwrap_or_else(|| (stand_in.clone(), false)));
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
        let mbs_x = p.sps.width_in_mbs() as usize;
        let mbs_y = p.sps.frame_height_in_mbs() as usize;
        let shared = self.workers.is_some();
        let pool = Some(self.pool.clone());
        let keep = if !p.reference {
            Keep::Nothing
        } else if p.sps.direct_8x8_inference {
            Keep::Corners
        } else {
            Keep::All
        };
        let frame = Arc::new(Frame::new(mbs_x, mbs_y, &self.limits, pool)?.keeping(keep));
        let conceal_from = self
            .last_reference
            .and_then(|s| self.stores.get(s))
            .and_then(Option::as_ref)
            .cloned();
        let job = Job {
            sps: p.sps,
            pps: p.pps,
            poc: p.poc,
            scales: p.scales,
            slices: p.slices,
            frame: Arc::clone(&frame),
            conceal_from,
            shared,
            limits: self.limits,
            index: self.ledger.open(),
            #[cfg(test)]
            panic: self.panic_jobs,
        };
        let found = match self.workers.as_mut() {
            Some(w) => w.send(job)?,
            None => Some(self.worker.run(&job, &self.pool)?),
        };
        self.take_back(found);
        let stored = Stored {
            frame,
            id: p.id,
            poc: p.stored_poc,
            crop: p.crop,
        };
        if let Some(s) = self.stores.get_mut(p.slot) {
            *s = Some(stored);
        }
        if let Some(c) = self.concealed.get_mut(p.slot) {
            *c = None;
        }
        self.stats.pictures += 1;
        match self.dpb.end_picture() {
            Ok(out) => {
                if let Some(d) = self.decoded.get_mut(p.slot) {
                    *d = true;
                }
                if p.reference {
                    self.last_reference = Some(p.slot);
                }
                self.output(&out, sink)
            }
            Err(_) => {
                self.stats.dropped_pictures += 1;
                Ok(())
            }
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
            scales: p.scales,
            slices: p.slices,
            frame: Arc::clone(&frame),
            conceal_from: None,
            shared: true,
            limits: self.limits,
            index: 0,
            panic: false,
        };
        drop(job);
        Some(frame)
    }
}

/// A finished copy of `source`'s samples, once it is finished, with no motion.
fn copy_of(source: &Frame, limits: &pieria_core::Limits) -> Result<Frame, DecodeError> {
    source.wait_all();
    let (mbs_x, mbs_y) = (source.mbs_x, source.mbs_y);
    let mut planes = Planes::new(mbs_x, mbs_y, 0, limits)?;
    let (w, cw) = (planes.width, planes.width / 2);
    for (y, line) in planes.y.chunks_exact_mut(w.max(1)).enumerate() {
        for (d, &s) in line.iter_mut().zip(source.luma(y)) {
            *d = s;
        }
    }
    for (comp, plane) in [&mut planes.cb, &mut planes.cr].into_iter().enumerate() {
        for (y, line) in plane.chunks_exact_mut(cw.max(1)).enumerate() {
            for (d, &s) in line.iter_mut().zip(source.chroma(comp, y)) {
                *d = s;
            }
        }
    }
    let frame = Frame::new(mbs_x, mbs_y, limits, None)?;
    frame.publish_whole((planes, Motion::new(mbs_x * mbs_y, limits)?));
    Ok(frame)
}
