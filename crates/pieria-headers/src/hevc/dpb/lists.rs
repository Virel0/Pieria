//! Reference picture lists (8.3.4).

use pieria_core::Error;

use super::{Dpb, ListEntry, RefLists};
use crate::hevc::slice::{SliceHeader, SliceType};
use crate::invalid;

impl Dpb {
    /// The reference picture lists of `slice`, a slice segment of the picture begun (8.3.4):
    /// each list's initial order repeats `RefPicSetStCurrBefore`, `RefPicSetStCurrAfter`
    /// (swapped for list 1) and `RefPicSetLtCurr` until it holds `NumPicTotalCurr` entries or
    /// the slice's active references, whichever is more; a list modification then picks its
    /// entries from it, else the first active ones are kept. An entry is None where the set's
    /// picture isn't stored.
    ///
    /// Refused: no picture begun, or a slice of another picture; a P or B slice whose set
    /// holds no picture it may refer to, or whose list entries name pictures past the set's.
    pub fn lists(&self, slice: &SliceHeader) -> Result<RefLists, Error> {
        let Some(current) = &self.current else {
            return Err(invalid("lists asked for with no picture begun"));
        };
        if slice.nal != current.nal || slice.slice_pic_order_cnt_lsb != current.lsb {
            return Err(invalid("lists asked for a slice of another picture"));
        }
        if slice.slice_type == SliceType::I {
            return Ok(RefLists::default());
        }
        let rps = &current.rps;
        let total = rps.num_pic_total_curr();
        if total == 0 {
            return Err(invalid("an inter slice with nothing to refer to"));
        }
        let entries = |lists: [&[Option<u8>]; 2]| -> Vec<Option<ListEntry>> {
            let short = lists.into_iter().flatten().map(|&s| entry(s, false));
            short
                .chain(rps.lt_curr.iter().map(|&s| entry(s, true)))
                .collect()
        };
        let l0 = entries([&rps.st_curr_before, &rps.st_curr_after]);
        let l0 = list(
            &l0,
            slice.num_ref_idx_l0_active_minus1,
            slice.list_entry_l0.as_deref(),
        )?;
        let l1 = if slice.slice_type == SliceType::B {
            let temp = entries([&rps.st_curr_after, &rps.st_curr_before]);
            list(
                &temp,
                slice.num_ref_idx_l1_active_minus1,
                slice.list_entry_l1.as_deref(),
            )?
        } else {
            Vec::new()
        };
        Ok(RefLists { l0, l1 })
    }
}

/// A list entry for the picture in `slot`, if stored.
fn entry(slot: Option<u8>, long_term: bool) -> Option<ListEntry> {
    slot.map(|slot| ListEntry { slot, long_term })
}

/// One list from its pictures in initial order (`NumPicTotalCurr` of them, not empty): the
/// temporary list repeats them to `NumRpsCurrTempList` entries (8-8, 8-10), and the list takes
/// `active_minus1` + 1 of its entries, in order or as `entries` name them (8-9, 8-11).
fn list(
    pictures: &[Option<ListEntry>],
    active_minus1: u8,
    entries: Option<&[u8]>,
) -> Result<Vec<Option<ListEntry>>, Error> {
    let active = usize::from(active_minus1) + 1;
    let temp: Vec<_> = pictures
        .iter()
        .cycle()
        .take(active.max(pictures.len()))
        .copied()
        .collect();
    match entries {
        None => Ok(temp.into_iter().take(active).collect()),
        Some(entries) => entries
            .iter()
            .take(active)
            .map(|&e| {
                let e = usize::from(e);
                temp.get(e)
                    .filter(|_| e < pictures.len())
                    .copied()
                    .ok_or(invalid("a list entry past the reference picture set"))
            })
            .collect(),
    }
}
