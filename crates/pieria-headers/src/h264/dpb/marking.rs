//! Picture numbers (8.2.4.1), decoded reference picture marking (8.2.5) and the frames inferred
//! for gaps in `frame_num` (8.2.5.2 and C.4.2).

use pieria_core::Error;

use super::store::{Pic, Store};
use super::{Current, Dpb, Marking, Output, Params};
use crate::h264::slice::{Mmco, RefPicMarking, blank};
use crate::h264::sps::Sps;
use crate::invalid;

/// What picture numbers are counted from: the current picture's `frame_num`, and whether it is
/// a frame (`parity` None) or which field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Numbering {
    pub(super) frame_num: u32,
    pub(super) max_frame_num: u32,
    pub(super) parity: Option<bool>,
}

impl Numbering {
    pub(super) fn new(current: &Current) -> Self {
        Self {
            frame_num: current.frame_num,
            max_frame_num: current.params.max_frame_num,
            parity: current.structure.parity(),
        }
    }

    /// `FrameNumWrap` of a short-term picture (8-27).
    pub(super) fn wrap(&self, frame_num: u32) -> i64 {
        if frame_num > self.frame_num {
            i64::from(frame_num) - i64::from(self.max_frame_num)
        } else {
            i64::from(frame_num)
        }
    }

    /// `CurrPicNum`.
    pub(super) fn current(&self) -> i64 {
        let frame_num = i64::from(self.frame_num);
        if self.parity.is_some() {
            2 * frame_num + 1
        } else {
            frame_num
        }
    }

    /// `MaxPicNum`.
    pub(super) fn max(&self) -> i64 {
        i64::from(self.max_frame_num) << u32::from(self.parity.is_some())
    }

    /// A frame's number (8-28 and 8-29), or a field's: twice the frame's, plus 1 with the
    /// current field's parity (8-30 to 8-33).
    fn of(&self, frame_number: i64, field: Option<bool>) -> i64 {
        match (self.parity, field) {
            (Some(current), Some(field)) => 2 * frame_number + i64::from(current == field),
            _ => frame_number,
        }
    }
}

/// The most frames inferred for one gap before skipping ahead, and after. Inferring a frame
/// pushes out the oldest short-term reference, and bumps a picture out when the buffer is full,
/// so after at most 16 references pushed out, 16 references added and 16 pictures bumped, each
/// further frame only pushes out the frame inferred before it. The last 16 inferred are those
/// left, whatever the gap's length.
const GAP_HEAD: u32 = 3 * 16 + 1;
const GAP_TAIL: u32 = 16;

impl Dpb {
    /// `PicNum` or `LongTermPicNum` of `pic`, if it is marked for reference: (whether it is
    /// long-term, the number).
    pub(super) fn number(&self, n: &Numbering, pic: Pic) -> Option<(bool, i64)> {
        let store = self.store(pic.slot)?;
        let marking = match pic.field {
            None => store.frame_marking(),
            Some(bottom) => store.field(bottom).marking,
        }?;
        Some(match marking {
            Marking::ShortTerm => (false, n.of(n.wrap(store.frame_num), pic.field)),
            Marking::LongTerm(idx) => (true, n.of(i64::from(idx), pic.field)),
        })
    }

    /// The frame (in a frame) or field (in a field) whose short- or long-term number is
    /// `number`.
    pub(super) fn find(&self, n: &Numbering, long: bool, number: i64) -> Option<Pic> {
        let fields: &[Option<bool>] = match n.parity {
            None => &[None],
            Some(_) => &[Some(false), Some(true)],
        };
        self.stored()
            .flat_map(|(slot, _)| fields.iter().map(move |&field| Pic { slot, field }))
            .find(|&pic| self.number(n, pic) == Some((long, number)))
    }

    fn set_marking(&mut self, pic: Pic, marking: Option<Marking>) {
        if let Some(store) = self.store_mut(pic.slot) {
            store.mark(pic.field, marking);
        }
    }

    /// Marks the picture just decoded and the stored ones (8.2.5.1).
    pub(super) fn mark(&mut self, current: &Current) -> Result<(), Error> {
        let n = Numbering::new(current);
        let this = Pic {
            slot: current.slot,
            field: n.parity,
        };
        let long = match &current.marking {
            Some(RefPicMarking::Idr {
                long_term_reference,
                ..
            }) => self.mark_idr(this, *long_term_reference),
            Some(RefPicMarking::Adaptive(ops)) => {
                let mut long = false;
                for &op in ops {
                    long |= self.operation(op, &n, this)?;
                }
                long
            }
            _ => {
                self.sliding_window(current, &n)?;
                false
            }
        };
        if !long {
            self.set_marking(this, Some(Marking::ShortTerm));
        }
        self.check_references(current.params.references)
    }

    /// An IDR picture's marking: every other picture unmarked, and this one long-term at 0 if
    /// `long_term_reference_flag` says so. Gives whether it did.
    fn mark_idr(&mut self, this: Pic, long: bool) -> bool {
        for (slot, entry) in self.stores.iter_mut().enumerate() {
            if let Some(store) = entry.as_mut().filter(|_| slot != this.slot) {
                store.mark(None, None);
            }
        }
        self.max_long_term_frame_idx = long.then_some(0);
        if long {
            self.set_marking(this, Some(Marking::LongTerm(0)));
        }
        long
    }

    /// The sliding window for the picture just decoded, but for a second field whose first is
    /// short-term, which it joins (8.2.5.3).
    fn sliding_window(&mut self, current: &Current, n: &Numbering) -> Result<(), Error> {
        let first_short = current.second_field
            && n.parity.is_some_and(|p| {
                self.store(current.slot)
                    .is_some_and(|s| s.field(!p).marking == Some(Marking::ShortTerm))
            });
        if first_short {
            return Ok(());
        }
        self.slide(n, current.params.references, Some(current.slot))
    }

    /// The sliding window (8.2.5.3): with `references` frames marked, the short-term one with
    /// the lowest `FrameNumWrap` (not `keep`'s) is unmarked.
    fn slide(
        &mut self,
        n: &Numbering,
        references: usize,
        keep: Option<usize>,
    ) -> Result<(), Error> {
        let short = self.stored().filter(|(_, s)| s.has_short()).count();
        let long = self
            .stored()
            .filter(|(_, s)| s.long_term_idx().is_some())
            .count();
        if short + long < references {
            return Ok(());
        }
        let oldest = self
            .stored()
            .filter(|&(slot, s)| Some(slot) != keep && s.has_short())
            .min_by_key(|&(slot, s)| (n.wrap(s.frame_num), slot))
            .map(|(slot, _)| slot)
            .ok_or(invalid("a sliding window with only long-term references"))?;
        // Only its short-term fields: the other field of a pair may be long-term (MMCO 3 or 6
        // on one field), and stays so.
        if let Some(store) = self.store_mut(oldest) {
            store.unmark_short();
        }
        Ok(())
    }

    /// One memory management control operation (8.2.5.4), `this` being the picture just
    /// decoded. Gives whether it marked that picture long-term (operation 6). In a stream that
    /// started midway, one unmarking a picture that isn't there names one from before the start,
    /// and does nothing.
    fn operation(&mut self, op: Mmco, n: &Numbering, this: Pic) -> Result<bool, Error> {
        let short = |d: u32| n.current() - i64::from(d) - 1;
        match op {
            Mmco::UnmarkShortTerm(d) => match self.find(n, false, short(d)) {
                Some(pic) => self.set_marking(pic, None),
                None if self.midway => {}
                None => return Err(invalid("operation 1 naming no short-term reference")),
            },
            Mmco::UnmarkLongTerm(number) => match self.find(n, true, i64::from(number)) {
                Some(pic) => self.set_marking(pic, None),
                None if self.midway => {}
                None => return Err(invalid("operation 2 naming no long-term reference")),
            },
            Mmco::ShortTermToLongTerm(d, idx) => {
                self.long_term_index(idx)?;
                let pic = self
                    .find(n, false, short(d))
                    .filter(|p| self.store(p.slot).is_some_and(|s| !s.non_existing))
                    .ok_or(invalid("operation 3 naming no short-term reference"))?;
                self.free_long_term(idx, pic.slot);
                self.set_marking(pic, Some(Marking::LongTerm(idx)));
            }
            Mmco::MaxLongTermFrameIdx(plus1) => {
                for store in self.stores.iter_mut().flatten() {
                    store.free_long_term(|idx| idx >= plus1);
                }
                self.max_long_term_frame_idx = plus1.checked_sub(1);
            }
            Mmco::UnmarkAll => {
                for store in self.stores.iter_mut().flatten() {
                    store.mark(None, None);
                }
                self.max_long_term_frame_idx = None;
            }
            Mmco::CurrentToLongTerm(idx) => {
                self.long_term_index(idx)?;
                self.free_long_term(idx, this.slot);
                self.set_marking(this, Some(Marking::LongTerm(idx)));
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `idx` is a long-term frame index the stream allows now (7.4.3.3).
    fn long_term_index(&self, idx: u32) -> Result<(), Error> {
        match self.max_long_term_frame_idx {
            Some(most) if idx <= most => Ok(()),
            _ => Err(invalid("a long-term frame index past the most allowed")),
        }
    }

    /// Unmarks the fields long-term at `idx` outside the store in `keep`, where the picture
    /// given it is (8.2.5.4.3 and 8.2.5.4.6).
    fn free_long_term(&mut self, idx: u32, keep: usize) {
        for (slot, entry) in self.stores.iter_mut().enumerate() {
            if let Some(store) = entry.as_mut().filter(|_| slot != keep) {
                store.free_long_term(|i| i == idx);
            }
        }
    }

    /// The limit on frames marked for reference (8.2.5.1): Max(`max_num_ref_frames`, 1).
    fn check_references(&self, references: usize) -> Result<(), Error> {
        let marked = self.stored().filter(|(_, s)| s.is_reference()).count();
        if marked > references {
            return Err(invalid("more reference frames than the sequence allows"));
        }
        Ok(())
    }

    /// Infers the frames left out between `prev`, `PrevRefFrameNum`, and `frame_num` (8.2.5.2
    /// and C.4.2), skipping those in the middle of a long gap (see [`GAP_HEAD`]).
    pub(super) fn fill_gap(
        &mut self,
        sps: &Sps,
        frame_num: u32,
        prev: u32,
        params: &Params,
        output: &mut Vec<Output>,
    ) -> Result<(), Error> {
        let max = params.max_frame_num;
        let missing = (i64::from(frame_num) - i64::from(prev) - 1).rem_euclid(i64::from(max));
        let missing = u32::try_from(missing).unwrap_or(0);
        let (head, tail) = if missing > GAP_HEAD + GAP_TAIL {
            (GAP_HEAD, missing - GAP_TAIL + 1)
        } else {
            (missing, missing + 1)
        };
        for step in (1..=head).chain(tail..=missing) {
            self.infer_frame(sps, (prev + step) % max, params, output)?;
        }
        Ok(())
    }

    /// Infers one frame: its order counts, unless they are coded as LSBs (8.2.5.2), the sliding
    /// window, and storing it, bumping pictures out to make room.
    fn infer_frame(
        &mut self,
        sps: &Sps,
        frame_num: u32,
        params: &Params,
        output: &mut Vec<Output>,
    ) -> Result<(), Error> {
        let order = if params.lsb_counts {
            None
        } else {
            let mut slice = blank(1, false, 0, 5, 0);
            slice.frame_num = frame_num;
            Some(self.counts.next(sps, &slice)?)
        };
        let n = Numbering {
            frame_num,
            max_frame_num: params.max_frame_num,
            parity: None,
        };
        self.slide(&n, params.references, None)?;
        self.remove_unused(None);
        while self.fullness() >= params.frames {
            self.bump(output)?;
        }
        let slot = self
            .free_slot(params)
            .ok_or(invalid("no free slot for an inferred frame"))?;
        if let Some(entry) = self.stores.get_mut(slot) {
            *entry = Some(Store::non_existing(frame_num, order));
        }
        self.prev_ref_frame_num = Some(frame_num);
        self.check_references(params.references)
    }
}

#[cfg(test)]
mod tests;
