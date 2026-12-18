//! Choosing each picture's slot and references, and when pictures are put out (clause 5.4):
//! a B or BI picture straight after it is decoded, an anchor once the next anchor comes.

use pieria_headers::vc1::PictureType;

use super::{Anchor, Picture, Stream};
use crate::decode::error::unsupported;
use crate::decode::vc1::{Job, SLOTS, Vc1Step};
use crate::decode::{DecodeError, Step};

impl Stream {
    /// Hands `p` on to decode in a slot of its own, with the anchors it refers to, and puts out
    /// what its coming allows. A skipped picture isn't decoded: it becomes an anchor in its
    /// anchor's slot.
    pub(super) fn picture(
        &mut self,
        p: Picture,
        steps: &mut Vec<Vc1Step>,
    ) -> Result<(), DecodeError> {
        if p.header.respic != 0 {
            return Err(unsupported(
                "VC-1 pictures coded at a smaller size (RESPIC)",
            ));
        }
        if p.header.range_reduced {
            return Err(unsupported("VC-1 range reduced pictures (RANGEREDFRM)"));
        }
        let kind = p.header.kind;
        let last = self.last;
        let previous = self.previous.filter(|a| a.linked);
        let needs_anchor = !matches!(kind, PictureType::I);
        let needs_earlier = matches!(kind, PictureType::B | PictureType::Bi);
        if (needs_anchor && last.is_none()) || (needs_earlier && previous.is_none()) {
            self.stats.skipped_pictures += 1;
            return Ok(());
        }
        let tag = p.tag;
        match kind {
            PictureType::Skipped => {
                self.put_out_anchor(steps, false);
                if let Some(last) = last {
                    self.previous = Some(last);
                    self.last = Some(Anchor { tag, ..last });
                    self.waiting = true;
                }
            }
            PictureType::I | PictureType::P => {
                self.put_out_anchor(steps, false);
                let reference = last.map(|a| a.slot);
                let slot = free_slot(&[reference]);
                let forward = reference.filter(|_| kind == PictureType::P);
                steps.push(Step::Decode(Box::new(job(p, slot, forward, None))));
                self.stats.pictures += 1;
                self.previous = last;
                self.last = Some(Anchor {
                    slot,
                    tag,
                    linked: true,
                });
                self.waiting = true;
            }
            PictureType::B | PictureType::Bi => {
                let (earlier, later) = (previous.map(|a| a.slot), last.map(|a| a.slot));
                let slot = free_slot(&[earlier, later]);
                let (forward, backward) = match kind {
                    PictureType::B => (earlier, later),
                    _ => (None, None),
                };
                steps.push(Step::Decode(Box::new(job(p, slot, forward, backward))));
                self.stats.pictures += 1;
                steps.push(Step::Output {
                    slot,
                    order: self.shown,
                    tag: self.reported(tag, false),
                });
                self.shown += 1;
            }
        }
        Ok(())
    }

    /// Puts out the last anchor, if it waits: as the next anchor comes, or with `ending` at
    /// the stream's end.
    pub(super) fn put_out_anchor(&mut self, steps: &mut Vec<Vc1Step>, ending: bool) {
        if let Some(last) = self.last.filter(|_| self.waiting) {
            steps.push(Step::Output {
                slot: last.slot,
                order: self.shown,
                tag: self.reported(last.tag, ending),
            });
            self.shown += 1;
            self.waiting = false;
        }
    }
}

/// The [`Job`] `p` makes in `slot`.
fn job(p: Picture, slot: u8, forward: Option<u8>, backward: Option<u8>) -> Job {
    Job {
        format: p.format,
        coding: p.coding,
        entry: p.entry,
        header: p.header,
        slot,
        forward,
        backward,
        bitstream: p.bitstream,
        slices: p.slices,
    }
}

/// The first slot none of `taken` is in.
fn free_slot(taken: &[Option<u8>]) -> u8 {
    (0..SLOTS).find(|s| !taken.contains(&Some(*s))).unwrap_or(0)
}
