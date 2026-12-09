//! Storing the decoded picture and putting pictures out (C.5.2.2 to C.5.2.4).

use super::{Current, Dpb, Marking, Output, slot_number};

impl Dpb {
    /// C.5.2.3: stores the current picture, marked "used for short-term reference", counts the
    /// latency of the pictures waiting after it in output order, and bumps pictures out while
    /// too many wait or one has waited too long.
    pub(super) fn store_current(&mut self, current: &Current, output: &mut Vec<Output>) {
        let poc = match self.stores.get_mut(current.slot) {
            Some(Some(s)) => {
                s.marking = Some(Marking::ShortTerm);
                s.in_dpb = true;
                s.poc
            }
            _ => return,
        };
        if current.output_flag {
            for s in self.stores.iter_mut().flatten() {
                if s.needed_for_output && s.poc > poc {
                    s.latency += 1;
                }
            }
        }
        if let Some(Some(s)) = self.stores.get_mut(current.slot) {
            s.needed_for_output = current.output_flag;
            s.latency = 0;
        }
        while self.too_many_waiting() {
            if !self.bump(output) {
                break;
            }
        }
    }

    /// Empties the slots of pictures neither waiting for output nor used for reference.
    pub(super) fn remove_unused(&mut self) {
        for store in &mut self.stores {
            if store.is_some_and(|s| s.in_dpb && !s.needed_for_output && s.marking.is_none()) {
                *store = None;
            }
        }
    }

    /// Whether more pictures wait than `sps_max_num_reorder_pics` allows, or one has waited
    /// `SpsMaxLatencyPictures` or more.
    pub(super) fn too_many_waiting(&self) -> bool {
        let Some(p) = self.active else { return false };
        let waiting = self.waiting().count();
        waiting > usize::from(p.reorder)
            || p.latency
                .is_some_and(|most| self.waiting().any(|(_, s)| s.latency >= most))
    }

    /// Whether the buffer holds `sps_max_dec_pic_buffering_minus1` + 1 pictures or more.
    pub(super) fn full(&self) -> bool {
        let Some(p) = self.active else { return false };
        let stored = self.stored().filter(|(_, s)| s.in_dpb).count();
        stored > usize::from(p.buffering_minus1)
    }

    /// The bumping process (C.5.2.4): puts out the waiting picture with the lowest order
    /// count, emptying its slot if it isn't used for reference. False when none waits.
    pub(super) fn bump(&mut self, output: &mut Vec<Output>) -> bool {
        let Some((slot, poc)) = self
            .waiting()
            .min_by_key(|(_, s)| s.poc)
            .map(|(slot, s)| (slot, s.poc))
        else {
            return false;
        };
        output.push(Output {
            slot: slot_number(slot),
            poc,
        });
        if let Some(store) = self.stores.get_mut(slot) {
            match store {
                Some(s) if s.marking.is_some() => s.needed_for_output = false,
                _ => *store = None,
            }
        }
        true
    }

    /// The pictures in the buffer waiting for output.
    fn waiting(&self) -> impl Iterator<Item = (usize, &super::Store)> {
        self.stored()
            .filter(|(_, s)| s.in_dpb && s.needed_for_output)
    }
}
