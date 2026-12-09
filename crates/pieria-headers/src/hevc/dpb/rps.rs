//! The reference picture set (8.3.2): which stored pictures the current one keeps, how they are
//! marked, the pictures 8.3.3 makes up where a stream starts at a CRA or BLA picture, and the
//! output and removal C.5.2.2 does before the picture is decoded.

use pieria_core::Error;

use super::{Dpb, Marking, Output, RefPicSet, Store, slot_number};
use crate::hevc::slice::SliceHeader;
use crate::hevc::sps::Sps;
use crate::invalid;

/// The five lists of order counts (8-5): long-term ones with whether their MSB was sent.
#[derive(Debug, Default)]
struct Pocs {
    st_curr_before: Vec<i32>,
    st_curr_after: Vec<i32>,
    st_foll: Vec<i32>,
    lt_curr: Vec<(i32, bool)>,
    lt_foll: Vec<(i32, bool)>,
}

impl Dpb {
    /// Applies the reference picture set of the picture `slice` begins, whose order count is
    /// `poc`: marks the stored pictures (8.3.2), empties or bumps the buffer (C.5.2.2), and
    /// makes up missing pictures (8.3.3), giving the set as slots.
    pub(super) fn apply_rps(
        &mut self,
        sps: &Sps,
        slice: &SliceHeader,
        poc: i32,
        no_rasl_output: bool,
        output: &mut Vec<Output>,
    ) -> Result<RefPicSet, Error> {
        let max_lsb = sps.max_pic_order_cnt_lsb();
        let pocs = pocs(sps, slice, poc)?;
        if slice.nal.is_irap() && no_rasl_output {
            for store in self.stores.iter_mut().flatten() {
                store.marking = None;
            }
        }
        let mask = i64::from(max_lsb) - 1;
        let lt_match = |stores: &[Option<Store>; super::MOST_SLOTS], (lt, msb): (i32, bool)| {
            stores.iter().position(|s| {
                s.is_some_and(|s| {
                    s.marking.is_some()
                        && if msb {
                            s.poc == lt
                        } else {
                            i64::from(s.poc) & mask == i64::from(lt)
                        }
                })
            })
        };
        let lt_curr: Vec<Option<usize>> = pocs
            .lt_curr
            .iter()
            .map(|&l| lt_match(&self.stores, l))
            .collect();
        let lt_foll: Vec<Option<usize>> = pocs
            .lt_foll
            .iter()
            .map(|&l| lt_match(&self.stores, l))
            .collect();
        for &slot in lt_curr.iter().chain(&lt_foll).flatten() {
            if let Some(Some(s)) = self.stores.get_mut(slot) {
                s.marking = Some(Marking::LongTerm);
            }
        }
        let st_match = |stores: &[Option<Store>; super::MOST_SLOTS], poc: i32| {
            stores.iter().position(|s| {
                s.is_some_and(|s| s.marking == Some(Marking::ShortTerm) && s.poc == poc)
            })
        };
        let mut set = SlotSet {
            st_curr_before: pocs
                .st_curr_before
                .iter()
                .map(|&p| st_match(&self.stores, p))
                .collect(),
            st_curr_after: pocs
                .st_curr_after
                .iter()
                .map(|&p| st_match(&self.stores, p))
                .collect(),
            st_foll: pocs
                .st_foll
                .iter()
                .map(|&p| st_match(&self.stores, p))
                .collect(),
            lt_curr,
            lt_foll,
        };
        let kept = set.all();
        for (slot, store) in self.stores.iter_mut().enumerate() {
            if let Some(s) = store
                && !kept.contains(&slot)
            {
                s.marking = None;
            }
        }
        self.make_room(slice, no_rasl_output, output);
        if no_rasl_output && (slice.nal.is_cra() || slice.nal.is_bla()) {
            self.generate(&pocs, &mut set)?;
        }
        Ok(set.slots())
    }

    /// C.5.2.2: before an IRAP picture that starts a sequence (not the stream's first), the
    /// buffer is emptied, without output if `NoOutputOfPriorPicsFlag` (always for a CRA
    /// picture, else `no_output_of_prior_pics_flag`), else by bumping every picture out; before
    /// any other picture, pictures neither waiting nor used for reference leave, and pictures
    /// are bumped out while too many wait or the buffer is full.
    fn make_room(&mut self, slice: &SliceHeader, no_rasl_output: bool, output: &mut Vec<Output>) {
        if slice.nal.is_irap() && no_rasl_output {
            let quiet = slice.nal.is_cra() || slice.no_output_of_prior_pics;
            if !quiet {
                while self.bump(output) {}
            }
            self.stores = Default::default();
            return;
        }
        self.remove_unused();
        while self.too_many_waiting() || self.full() {
            if !self.bump(output) {
                break;
            }
        }
    }

    /// 8.3.3: a picture made up for each entry of `RefPicSetStFoll` and `RefPicSetLtFoll` the
    /// buffer doesn't hold. A long-term one sent without its MSB gets its LSB as its count.
    fn generate(&mut self, pocs: &Pocs, set: &mut SlotSet) -> Result<(), Error> {
        let wanted = pocs
            .st_foll
            .iter()
            .map(|&p| (p, Marking::ShortTerm))
            .zip(set.st_foll.iter_mut())
            .chain(
                pocs.lt_foll
                    .iter()
                    .map(|&(p, _)| (p, Marking::LongTerm))
                    .zip(set.lt_foll.iter_mut()),
            );
        for ((poc, marking), slot) in wanted {
            if slot.is_some() {
                continue;
            }
            let free = self.free_slot().ok_or(invalid(
                "no free slot for a picture made up for a missing one",
            ))?;
            if let Some(entry) = self.stores.get_mut(free) {
                *entry = Some(Store {
                    poc,
                    marking: Some(marking),
                    needed_for_output: false,
                    latency: 0,
                    generated: true,
                    in_dpb: true,
                });
            }
            *slot = Some(free);
        }
        Ok(())
    }
}

/// The set as slot indices into the buffer.
struct SlotSet {
    st_curr_before: Vec<Option<usize>>,
    st_curr_after: Vec<Option<usize>>,
    st_foll: Vec<Option<usize>>,
    lt_curr: Vec<Option<usize>>,
    lt_foll: Vec<Option<usize>>,
}

impl SlotSet {
    fn all(&self) -> Vec<usize> {
        [
            &self.st_curr_before,
            &self.st_curr_after,
            &self.st_foll,
            &self.lt_curr,
            &self.lt_foll,
        ]
        .into_iter()
        .flatten()
        .flatten()
        .copied()
        .collect()
    }

    fn slots(self) -> RefPicSet {
        let to = |v: Vec<Option<usize>>| v.into_iter().map(|s| s.map(slot_number)).collect();
        RefPicSet {
            st_curr_before: to(self.st_curr_before),
            st_curr_after: to(self.st_curr_after),
            st_foll: to(self.st_foll),
            lt_curr: to(self.lt_curr),
            lt_foll: to(self.lt_foll),
        }
    }
}

/// The order counts of the set (8-5, with 7-52 for the long-term pictures' MSB cycles); empty
/// for an IDR picture. Refused: a long-term count outside 32 bits.
fn pocs(sps: &Sps, slice: &SliceHeader, poc: i32) -> Result<Pocs, Error> {
    let mut p = Pocs::default();
    if slice.nal.is_idr() {
        return Ok(p);
    }
    if let Some(set) = slice.short_term_set(sps) {
        for e in &set.negative {
            let list = if e.used_by_curr_pic {
                &mut p.st_curr_before
            } else {
                &mut p.st_foll
            };
            list.push(offset(poc, i64::from(e.delta_poc))?);
        }
        for e in &set.positive {
            let list = if e.used_by_curr_pic {
                &mut p.st_curr_after
            } else {
                &mut p.st_foll
            };
            list.push(offset(poc, i64::from(e.delta_poc))?);
        }
    }
    let max_lsb = i64::from(sps.max_pic_order_cnt_lsb());
    let mut cycle = 0i64;
    for (i, l) in slice.long_term.iter().enumerate() {
        let restart = i == 0 || i == usize::from(slice.num_long_term_sps);
        cycle = if restart { 0 } else { cycle } + i64::from(l.delta_poc_msb_cycle_lt);
        let mut lt = i64::from(l.poc_lsb_lt);
        if l.delta_poc_msb_present {
            lt += i64::from(poc) - cycle * max_lsb - (i64::from(poc) & (max_lsb - 1));
        }
        let lt = i32::try_from(lt).map_err(|_| invalid(FAR))?;
        let list = if l.used_by_curr_pic_lt {
            &mut p.lt_curr
        } else {
            &mut p.lt_foll
        };
        list.push((lt, l.delta_poc_msb_present));
    }
    Ok(p)
}

const FAR: &str = "a reference picture's order count outside 32 bits";

fn offset(poc: i32, delta: i64) -> Result<i32, Error> {
    i32::try_from(i64::from(poc) + delta).map_err(|_| invalid(FAR))
}
