//! Reference picture lists: their initial order (8.2.4.2) and the slice's modifications
//! (8.2.4.3).

use std::cmp::Reverse;

use pieria_core::Error;

use super::marking::Numbering;
use super::store::{Pic, Store, slot_number};
use super::{Current, Dpb, ListEntry, Marking, RefLists, Structure};
use crate::h264::slice::{ListModification, SliceHeader, SliceKind};
use crate::invalid;

impl Dpb {
    /// The reference picture lists of `slice`, a slice of the picture begun: initialised from
    /// the stored pictures, cut or filled with "no reference picture" to the slice's active
    /// references, and modified as the slice says.
    ///
    /// Refused: no picture begun, a slice of another picture (its frame number, structure or
    /// IDR flag differs), and a modification naming a picture that isn't a reference as it says,
    /// or is a frame inferred for a gap. In a stream that started midway, one naming a picture
    /// that isn't there puts "no reference picture" in its place instead.
    pub fn lists(&self, slice: &SliceHeader) -> Result<RefLists, Error> {
        let current = self
            .current
            .as_ref()
            .ok_or(invalid("lists asked for with no picture begun"))?;
        if Structure::of(slice) != current.structure
            || slice.frame_num != current.frame_num
            || slice.idr != current.idr
        {
            return Err(invalid("a slice of another picture than the one begun"));
        }
        let n = Numbering::new(current);
        let (l0, l1) = match slice.kind() {
            SliceKind::I | SliceKind::Si => return Ok(RefLists::default()),
            SliceKind::P | SliceKind::Sp => (self.p_list(&n), None),
            SliceKind::B => {
                let (l0, l1) = self.b_lists(current, &n);
                (l0, Some(l1))
            }
        };
        let active = |minus1: u8| usize::from(minus1) + 1;
        let l0 = self.modified(
            l0,
            &slice.modifications_l0,
            active(slice.num_ref_idx_l0_active_minus1),
            &n,
        )?;
        let l1 = match l1 {
            Some(l1) => self.modified(
                l1,
                &slice.modifications_l1,
                active(slice.num_ref_idx_l1_active_minus1),
                &n,
            )?,
            None => Vec::new(),
        };
        Ok(RefLists {
            l0: self.entries(&l0, &n),
            l1: self.entries(&l1, &n),
        })
    }

    /// The slots of the stores `keep` picks, stably sorted by `key`.
    fn sorted<K: Ord>(
        &self,
        keep: impl Fn(&Store) -> bool,
        key: impl Fn(&Store) -> K,
    ) -> Vec<usize> {
        let mut picked: Vec<(K, usize)> = self
            .stored()
            .filter(|(_, s)| keep(s))
            .map(|(slot, s)| (key(s), slot))
            .collect();
        picked.sort_by(|a, b| a.0.cmp(&b.0));
        picked.into_iter().map(|(_, slot)| slot).collect()
    }

    /// Long-term references, by `LongTermPicNum` (frames, 8.2.4.2.1) or `LongTermFrameIdx`
    /// (fields' frames, 8.2.4.2.2 and 8.2.4.2.4), both the index here.
    fn long_terms(&self, n: &Numbering) -> Vec<Pic> {
        match n.parity {
            None => frames(self.sorted(
                |s| matches!(s.frame_marking(), Some(Marking::LongTerm(_))),
                Store::long_term_idx,
            )),
            Some(parity) => {
                let long = self.sorted(|s| s.long_term_idx().is_some(), Store::long_term_idx);
                self.alternate(&long, parity, true)
            }
        }
    }

    /// The initial list of a P or SP slice (8.2.4.2.1 and 8.2.4.2.2): short-term references
    /// by descending `PicNum` (`FrameNumWrap` for fields' frames), then long-term ones.
    fn p_list(&self, n: &Numbering) -> Vec<Pic> {
        let wrap = |s: &Store| Reverse(n.wrap(s.frame_num));
        let mut list = match n.parity {
            None => frames(self.sorted(|s| s.frame_marking() == Some(Marking::ShortTerm), wrap)),
            Some(parity) => self.alternate(&self.sorted(Store::has_short, wrap), parity, false),
        };
        list.extend(self.long_terms(n));
        list
    }

    /// The initial lists of a B slice (8.2.4.2.3 and 8.2.4.2.4): short-term references before
    /// the picture in output order, nearest first, then those after it, for list 0; the other
    /// way round for list 1; then long-term ones. Frames inferred without order counts are
    /// left out. When list 1 has more than one entry and equals list 0, its first two swap.
    fn b_lists(&self, current: &Current, n: &Numbering) -> (Vec<Pic>, Vec<Pic>) {
        let this = current.order.picture();
        let keep = |s: &Store| match n.parity {
            None => s.frame_marking() == Some(Marking::ShortTerm),
            Some(_) => s.has_short(),
        };
        let ascending = self.sorted(|s| keep(s) && s.order().is_some(), Store::order);
        let order = |slot: &usize| self.store(*slot).and_then(Store::order).unwrap_or(0);
        // A field counts a frame with the same order count as before it; a frame can't have one.
        let before =
            |slot: &usize| order(slot) < this || (n.parity.is_some() && order(slot) == this);
        let after = |slot: &usize| order(slot) > this;
        let l0: Vec<usize> = (ascending.iter().rev().filter(|s| before(s)))
            .chain(ascending.iter().filter(|s| !before(s)))
            .copied()
            .collect();
        let l1: Vec<usize> = (ascending.iter().filter(|s| after(s)))
            .chain(ascending.iter().rev().filter(|s| !after(s)))
            .copied()
            .collect();
        let [mut l0, mut l1] = [l0, l1].map(|frames_by_order| match n.parity {
            None => frames(frames_by_order),
            Some(parity) => self.alternate(&frames_by_order, parity, false),
        });
        let long = self.long_terms(n);
        l0.extend(&long);
        l1.extend(long);
        if l1.len() > 1 && l1 == l0 {
            l1.swap(0, 1);
        }
        (l0, l1)
    }

    /// Fields from a list of frames (8.2.4.2.5): short-term (`long` false) or long-term ones,
    /// alternating parity from the current field's, each parity in the frames' order; once one
    /// parity runs out, the other's rest.
    fn alternate(&self, frames: &[usize], parity: bool, long: bool) -> Vec<Pic> {
        let wanted = |m: Option<Marking>| match m {
            Some(Marking::ShortTerm) => !long,
            Some(Marking::LongTerm(_)) => long,
            None => false,
        };
        let pick = |bottom: bool| {
            frames
                .iter()
                .filter(move |&&slot| {
                    self.store(slot)
                        .is_some_and(|s| wanted(s.field(bottom).marking))
                })
                .map(move |&slot| Pic {
                    slot,
                    field: Some(bottom),
                })
        };
        let (mut same, mut other) = (pick(parity), pick(!parity));
        let mut list = Vec::new();
        loop {
            let Some(pic) = same.next() else {
                list.extend(other);
                break;
            };
            list.push(pic);
            let Some(pic) = other.next() else {
                list.extend(same);
                break;
            };
            list.push(pic);
        }
        list
    }

    /// `initial` cut or filled to `active` entries, then modified by `steps` (8.2.4.3).
    fn modified(
        &self,
        initial: Vec<Pic>,
        steps: &[ListModification],
        active: usize,
        n: &Numbering,
    ) -> Result<Vec<Option<Pic>>, Error> {
        let mut list: Vec<Option<Pic>> = initial
            .into_iter()
            .map(Some)
            .chain(std::iter::repeat(None))
            .take(active + 1)
            .collect();
        let mut predicted = n.current();
        for (index, &step) in steps.iter().enumerate() {
            if index >= active {
                return Err(invalid("more list modifications than references"));
            }
            let key = named(step, &mut predicted, n);
            let pic = self.find(n, key.0, key.1);
            let inferred = pic.is_some_and(|p| self.store(p.slot).is_none_or(|s| s.non_existing));
            if inferred || (pic.is_none() && !self.midway) {
                return Err(invalid("a list modification naming no stored reference"));
            }
            self.place(&mut list, index, pic, key, n);
        }
        list.truncate(active);
        Ok(list)
    }

    /// Puts `pic`, whose number is `key` whether or not it's there, at `index` of a list one
    /// longer than the slice's active references, the entries from there moving down and a later
    /// copy of it dropped (8-37 and 8-38).
    fn place(
        &self,
        list: &mut Vec<Option<Pic>>,
        index: usize,
        pic: Option<Pic>,
        key: (bool, i64),
        n: &Numbering,
    ) {
        list.insert(index, pic);
        list.pop();
        let mut kept = index + 1;
        for at in index + 1..list.len() {
            let entry = list.get(at).copied().flatten();
            if entry.and_then(|p| self.number(n, p)) != Some(key) {
                if let Some(place) = list.get_mut(kept) {
                    *place = entry;
                }
                kept += 1;
            }
        }
    }

    /// A list as its entries are given out.
    fn entries(&self, list: &[Option<Pic>], n: &Numbering) -> Vec<Option<ListEntry>> {
        list.iter()
            .map(|pic| {
                pic.map(|p| ListEntry {
                    slot: slot_number(p.slot),
                    structure: Structure::from_parity(p.field),
                    long_term: self.number(n, p).is_some_and(|(long, _)| long),
                })
            })
            .collect()
    }
}

/// Which picture a modification step names: whether it is long-term, and its `picNumLX`
/// (8-34 to 8-36, moving `predicted`, `picNumLXPred`, on) or `long_term_pic_num`.
fn named(step: ListModification, predicted: &mut i64, n: &Numbering) -> (bool, i64) {
    let (current, max) = (n.current(), n.max());
    let no_wrap = match step {
        ListModification::Subtract(d) => {
            let below = *predicted - i64::from(d) - 1;
            if below < 0 { below + max } else { below }
        }
        ListModification::Add(d) => {
            let above = *predicted + i64::from(d) + 1;
            if above >= max { above - max } else { above }
        }
        ListModification::LongTerm(number) => return (true, i64::from(number)),
    };
    *predicted = no_wrap;
    (
        false,
        if no_wrap > current {
            no_wrap - max
        } else {
            no_wrap
        },
    )
}

/// Frames in the given slots.
fn frames(slots: Vec<usize>) -> Vec<Pic> {
    slots
        .into_iter()
        .map(|slot| Pic { slot, field: None })
        .collect()
}

#[cfg(test)]
mod tests;
