//! The decoded picture buffer's frame stores (C.4.1): each holds a frame, a field pair or a
//! lone field, with each field's marking; and storing pictures and putting them out (C.4.4 and
//! C.4.5).

use pieria_core::Error;

use super::{Current, Dpb, Marking, Output, Params, Reference, Structure};
use crate::h264::poc::PicOrderCnt;
use crate::invalid;

/// One field of a stored picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Field {
    /// Whether it was decoded (or inferred, in a frame inferred for a gap).
    pub(super) decoded: bool,
    /// How it is marked for reference, if it is.
    pub(super) marking: Option<Marking>,
    /// Its order count, if it has one.
    pub(super) order: Option<i32>,
}

/// A frame store: one slot of the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Store {
    pub(super) top: Field,
    pub(super) bottom: Field,
    /// `FrameNum`: 0 after memory management operation 5.
    pub(super) frame_num: u32,
    /// Whether its pictures were coded as references (`nal_ref_idc` not 0).
    pub(super) reference: bool,
    /// Whether it is a frame inferred for a gap in `frame_num`.
    pub(super) non_existing: bool,
    /// "Needed for output".
    pub(super) needed_for_output: bool,
    /// Whether it counts in the buffer's fullness: false while its picture is being decoded,
    /// and for a field put out at once (C.4.5.2) whose second field may still come.
    pub(super) in_dpb: bool,
}

/// A frame (`field` None) or one field of a store, as lists and marking name pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pic {
    pub(super) slot: usize,
    pub(super) field: Option<bool>,
}

impl Store {
    /// A store for a picture begun.
    pub(super) fn new(frame_num: u32, reference: bool) -> Self {
        Self {
            top: Field::default(),
            bottom: Field::default(),
            frame_num,
            reference,
            non_existing: false,
            needed_for_output: false,
            in_dpb: false,
        }
    }

    /// A frame inferred for a gap in `frame_num` (8.2.5.2): short-term, not output.
    pub(super) fn non_existing(frame_num: u32, order: Option<PicOrderCnt>) -> Self {
        let field = |order| Field {
            decoded: true,
            marking: Some(Marking::ShortTerm),
            order,
        };
        Self {
            top: field(order.and_then(|o| o.top)),
            bottom: field(order.and_then(|o| o.bottom)),
            frame_num,
            reference: true,
            non_existing: true,
            needed_for_output: false,
            in_dpb: true,
        }
    }

    /// The top field, or the bottom one.
    pub(super) fn field(&self, bottom: bool) -> &Field {
        if bottom { &self.bottom } else { &self.top }
    }

    /// The fields `parity` names: one, or both for a frame.
    fn fields_mut(&mut self, parity: Option<bool>) -> impl Iterator<Item = &mut Field> {
        let (top, bottom) = (&mut self.top, &mut self.bottom);
        let (with_top, with_bottom) = match parity {
            None => (true, true),
            Some(bottom) => (!bottom, bottom),
        };
        [with_top.then_some(top), with_bottom.then_some(bottom)]
            .into_iter()
            .flatten()
    }

    /// Gives the fields `parity` names their order counts.
    pub(super) fn set_order(&mut self, parity: Option<bool>, order: PicOrderCnt) {
        if parity != Some(true) {
            self.top.order = order.top;
        }
        if parity != Some(false) {
            self.bottom.order = order.bottom;
        }
    }

    pub(super) fn set_decoded(&mut self, parity: Option<bool>) {
        self.fields_mut(parity).for_each(|f| f.decoded = true);
    }

    /// Takes a field back out, as if never decoded.
    pub(super) fn clear_field(&mut self, parity: Option<bool>) {
        self.fields_mut(parity).for_each(|f| *f = Field::default());
    }

    pub(super) fn mark(&mut self, parity: Option<bool>, marking: Option<Marking>) {
        self.fields_mut(parity).for_each(|f| f.marking = marking);
    }

    /// Unmarks its short-term fields, leaving a long-term one as it is.
    pub(super) fn unmark_short(&mut self) {
        for f in self.fields_mut(None) {
            if f.marking == Some(Marking::ShortTerm) {
                f.marking = None;
            }
        }
    }

    /// Unmarks its long-term fields whose `LongTermFrameIdx` `unmark` picks.
    pub(super) fn free_long_term(&mut self, unmark: impl Fn(u32) -> bool) {
        for f in self.fields_mut(None) {
            if matches!(f.marking, Some(Marking::LongTerm(idx)) if unmark(idx)) {
                f.marking = None;
            }
        }
    }

    pub(super) fn is_reference(&self) -> bool {
        self.top.marking.is_some() || self.bottom.marking.is_some()
    }

    /// Whether a field is short-term.
    pub(super) fn has_short(&self) -> bool {
        [self.top.marking, self.bottom.marking].contains(&Some(Marking::ShortTerm))
    }

    /// The lowest `LongTermFrameIdx` of its long-term fields, if any.
    pub(super) fn long_term_idx(&self) -> Option<u32> {
        [self.top.marking, self.bottom.marking]
            .into_iter()
            .filter_map(|m| match m {
                Some(Marking::LongTerm(idx)) => Some(idx),
                _ => None,
            })
            .min()
    }

    /// How it is marked as a frame or field pair: both fields decoded and marked alike.
    pub(super) fn frame_marking(&self) -> Option<Marking> {
        let both =
            self.top.decoded && self.bottom.decoded && self.top.marking == self.bottom.marking;
        both.then_some(self.top.marking).flatten()
    }

    /// `PicOrderCnt()` (8-1): the lower count of its decoded fields.
    pub(super) fn order(&self) -> Option<i32> {
        let counts = self.counts();
        counts.top.into_iter().chain(counts.bottom).min()
    }

    /// The order counts of its decoded fields.
    pub(super) fn counts(&self) -> PicOrderCnt {
        let count = |f: &Field| f.order.filter(|_| f.decoded);
        PicOrderCnt {
            top: count(&self.top),
            bottom: count(&self.bottom),
        }
    }

    pub(super) fn reference_at(&self, slot: usize) -> Reference {
        let marking = |f: &Field| f.marking.filter(|_| f.decoded);
        Reference {
            slot: slot_number(slot),
            frame_num: self.frame_num,
            top: marking(&self.top),
            bottom: marking(&self.bottom),
            non_existing: self.non_existing,
            order: self.counts(),
        }
    }
}

/// A slot's number: below [`super::MOST_SLOTS`], so it fits.
pub(super) fn slot_number(slot: usize) -> u8 {
    u8::try_from(slot).unwrap_or(u8::MAX)
}

impl Dpb {
    /// Every store, with its slot.
    pub(super) fn stored(&self) -> impl Iterator<Item = (usize, &Store)> {
        self.stores
            .iter()
            .enumerate()
            .filter_map(|(slot, s)| Some((slot, s.as_ref()?)))
    }

    pub(super) fn store(&self, slot: usize) -> Option<&Store> {
        self.stores.get(slot)?.as_ref()
    }

    pub(super) fn store_mut(&mut self, slot: usize) -> Option<&mut Store> {
        self.stores.get_mut(slot)?.as_mut()
    }

    /// The lowest empty slot of the sequence's.
    pub(super) fn free_slot(&self, params: &Params) -> Option<usize> {
        self.stores
            .iter()
            .take(params.frames + 1)
            .position(Option::is_none)
    }

    /// The DPB fullness: the stores it counts.
    pub(super) fn fullness(&self) -> usize {
        self.stored().filter(|(_, s)| s.in_dpb).count()
    }

    /// Empties the stores neither needed for output nor used for reference, but `keep`'s.
    pub(super) fn remove_unused(&mut self, keep: Option<usize>) {
        for (slot, entry) in self.stores.iter_mut().enumerate() {
            if Some(slot) != keep
                && entry.is_some_and(|s| s.in_dpb && !s.needed_for_output && !s.is_reference())
            {
                *entry = None;
            }
        }
    }

    /// The first picture waiting to be put out: the lowest order count, then the lowest slot.
    fn first_waiting(&self) -> Option<(i32, usize)> {
        self.stored()
            .filter(|(_, s)| s.in_dpb && s.needed_for_output)
            .filter_map(|(slot, s)| Some((s.order()?, slot)))
            .min()
    }

    /// The "bumping" process (C.4.5.3): puts out the first picture waiting.
    pub(super) fn bump(&mut self, output: &mut Vec<Output>) -> Result<(), Error> {
        let (_, slot) = self.first_waiting().ok_or(invalid(
            "a decoded picture buffer full of reference pictures",
        ))?;
        self.put_out(slot, output);
        Ok(())
    }

    /// Puts out every picture waiting, in order, and empties every store but `current`'s
    /// (C.4.4, at an IDR picture or memory management operation 5).
    pub(super) fn bump_all(&mut self, current: usize, output: &mut Vec<Output>) {
        while self.bump(output).is_ok() {}
        for (slot, entry) in self.stores.iter_mut().enumerate() {
            if slot != current && entry.is_some_and(|s| s.in_dpb) {
                *entry = None;
            }
        }
    }

    /// Puts out the picture in `slot`, emptying it unless it stays for reference.
    fn put_out(&mut self, slot: usize, output: &mut Vec<Output>) {
        let Some(entry) = self.stores.get_mut(slot) else {
            return;
        };
        if let Some(store) = entry {
            output.push(Output {
                slot: slot_number(slot),
                order: store.counts(),
            });
            store.needed_for_output = false;
            if !store.is_reference() || !store.in_dpb {
                *entry = None;
            }
        }
    }

    /// Stores the picture just decoded (C.4.5.1 and C.4.5.2), bumping pictures out to make room,
    /// or puts it out at once: a non-reference picture that comes before every picture
    /// waiting, when the buffer is full. A second field joins its first; one whose first field
    /// was put out at once goes out with it now.
    pub(super) fn store_current(
        &mut self,
        current: &Current,
        output: &mut Vec<Output>,
    ) -> Result<(), Error> {
        let slot = current.slot;
        if current.second_field {
            if self.store(slot).is_some_and(|s| !s.in_dpb) {
                self.put_out(slot, output);
            }
            return Ok(());
        }
        loop {
            if self.fullness() < current.params.frames {
                if let Some(store) = self.store_mut(slot) {
                    (store.in_dpb, store.needed_for_output) = (true, true);
                }
                return Ok(());
            }
            let first = self.first_waiting().map(|(order, _)| order);
            let mine = self.store(slot).and_then(Store::order);
            if !current.reference && first.is_none_or(|first| mine.is_some_and(|m| m < first)) {
                if let Some(store) = self.store_mut(slot) {
                    store.needed_for_output = true;
                }
                if current.structure == Structure::Frame {
                    self.put_out(slot, output);
                }
                return Ok(());
            }
            self.bump(output)?;
        }
    }

    /// Ends the wait for the last picture's second field: a first field that was put out at
    /// once goes out alone.
    pub(super) fn finish_first_field(&mut self, output: &mut Vec<Output>) {
        if let Some(slot) = self.first_field.take()
            && self.store(slot).is_some_and(|s| !s.in_dpb)
        {
            self.put_out(slot, output);
        }
    }
}
