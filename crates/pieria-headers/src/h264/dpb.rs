//! H.264's decoded picture buffer, as a decoder handing pictures to a GPU must keep it (ITU-T
//! H.264, clauses 8.2.4, 8.2.5 and C.4): Vulkan Video and VA-API decode a picture's samples, but
//! leave it to the application to say which stored pictures it refers to, in which slots, and
//! to put the decoded pictures out in order.
//!
//! [`Dpb`] is driven a picture at a time: [`Dpb::begin_picture`] with its first slice header,
//! [`Dpb::lists`] for each slice, [`Dpb::end_picture`] once its slices are decoded, and
//! [`Dpb::flush`] at the end of the stream. Each picture gets a slot, an index below
//! [`slot_count`] that stays its own while it is stored; pictures leave the buffer, freeing their
//! slots, once output and no longer used for reference.

use pieria_core::Error;

use super::poc::{PicOrderCnt, PicOrderCntState};
use super::slice::{Mmco, RefPicMarking, SliceHeader};
use super::sps::Sps;
use crate::invalid;

mod lists;
mod marking;
mod size;
mod store;

use size::Params;
pub use size::{dpb_frames, level_frames, slot_count};
use store::Store;

/// The most slots a stream can need: 16 stored frames and the picture being decoded.
pub const MOST_SLOTS: usize = size::MOST_FRAMES + 1;

/// Whether a picture is a frame or one of its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Structure {
    /// A frame, or both fields of a stored frame or field pair.
    Frame,
    /// The top field.
    Top,
    /// The bottom field.
    Bottom,
}

impl Structure {
    /// The field's parity, true for the bottom one; None for a frame.
    fn parity(self) -> Option<bool> {
        match self {
            Self::Frame => None,
            Self::Top => Some(false),
            Self::Bottom => Some(true),
        }
    }

    fn of(slice: &SliceHeader) -> Self {
        match (slice.field_pic, slice.bottom_field) {
            (false, _) => Self::Frame,
            (true, false) => Self::Top,
            (true, true) => Self::Bottom,
        }
    }

    fn from_parity(parity: Option<bool>) -> Self {
        match parity {
            None => Self::Frame,
            Some(false) => Self::Top,
            Some(true) => Self::Bottom,
        }
    }
}

/// How a stored field is marked for reference (8.2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marking {
    /// "Used for short-term reference", known by its frame number.
    ShortTerm,
    /// "Used for long-term reference", with its `LongTermFrameIdx`.
    LongTerm(u32),
}

/// A stored picture with at least one field used for reference, as Vulkan Video's reference
/// slots and VA-API's `ReferenceFrames` describe them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    /// Its slot.
    pub slot: u8,
    /// `FrameNum`: the `frame_num` it was decoded with, or inferred for it.
    pub frame_num: u32,
    /// How its top field is marked, if it is a reference.
    pub top: Option<Marking>,
    /// How its bottom field is marked, if it is a reference.
    pub bottom: Option<Marking>,
    /// Whether it is a frame inferred for a gap in `frame_num` (8.2.5.2), with no samples.
    pub non_existing: bool,
    /// The order counts of the fields it holds; none for a frame inferred in a stream whose
    /// order counts are coded as LSBs (type 0), which H.264 leaves without.
    pub order: PicOrderCnt,
}

/// A picture begun with [`Dpb::begin_picture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The slot to decode it into. A second field has its first field's slot.
    pub slot: u8,
    /// Whether it is a frame or a field.
    pub structure: Structure,
    /// Whether it is the second field of a field pair whose first field is in `slot`.
    pub second_field: bool,
    /// Its order counts (8.2.1).
    pub order: PicOrderCnt,
    /// Every stored picture it may refer to, a second field's first field among them; none for
    /// an IDR picture, which drops them.
    pub references: Vec<Reference>,
    /// Pictures put out in beginning it, in output order: see [`Output`].
    pub output: Vec<Output>,
}

/// One entry of a reference picture list: a frame or field in a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListEntry {
    /// The slot it is stored in.
    pub slot: u8,
    /// The frame (in a frame's list) or one of its fields (in a field's).
    pub structure: Structure,
    /// Whether it is a long-term reference.
    pub long_term: bool,
}

/// A slice's reference picture lists, `RefPicList0` and `RefPicList1` (8.2.4), each as long as
/// the slice's active references. An entry is None where H.264 has "no reference picture": the
/// stream refers to more pictures than are stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefLists {
    /// List 0, empty in I and SI slices.
    pub l0: Vec<Option<ListEntry>>,
    /// List 1, empty but in B slices.
    pub l1: Vec<Option<ListEntry>>,
}

/// A decoded picture to put out (C.4.5.3), in output order. Its slot may go to the next
/// picture begun, so use its samples before decoding into that slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    /// Its slot.
    pub slot: u8,
    /// The order counts of the fields it holds: a frame or field pair has both, a field
    /// stored alone one.
    pub order: PicOrderCnt,
}

/// The picture between [`Dpb::begin_picture`] and [`Dpb::end_picture`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Current {
    slot: usize,
    structure: Structure,
    second_field: bool,
    idr: bool,
    reference: bool,
    /// Its `frame_num`.
    frame_num: u32,
    order: PicOrderCnt,
    marking: Option<RefPicMarking>,
    params: Params,
}

impl Current {
    /// Whether it holds memory management control operation 5.
    fn resets(&self) -> bool {
        matches!(&self.marking, Some(RefPicMarking::Adaptive(ops)) if ops.contains(&Mmco::UnmarkAll))
    }
}

/// The decoded picture buffer of one H.264 stream: the pictures kept for reference or output,
/// each in a slot, their marking (8.2.5), the frames inferred for gaps in `frame_num`, each
/// slice's reference lists (8.2.4), and output in order (C.4's "bumping").
///
/// A stream may start at a picture that isn't IDR, as broadcasts do at a recovery point: the
/// pictures before it are missing, so lists may hold "no reference picture" where they would
/// be, and until the next IDR picture, operations unmarking them do nothing. Nothing it holds
/// grows with the stream: at most [`MOST_SLOTS`] pictures and lists of 32. A call that fails
/// leaves the buffer as it was before it, and a picture whose end fails is dropped, neither
/// stored nor output.
#[derive(Debug, Clone, Default)]
pub struct Dpb {
    stores: [Option<Store>; MOST_SLOTS],
    /// The sequence's values, from its first picture.
    active: Option<Params>,
    counts: PicOrderCntState,
    /// `PrevRefFrameNum`, unknown until a picture is decoded.
    prev_ref_frame_num: Option<u32>,
    /// `MaxLongTermFrameIdx`: None is "no long-term frame indices".
    max_long_term_frame_idx: Option<u32>,
    current: Option<Current>,
    /// Whether the stream started at a picture that isn't IDR and has had none since: the
    /// pictures before its start are missing, and it may still name them.
    midway: bool,
    /// The slot of the last picture, when it was a first field, which the next may pair with.
    first_field: Option<usize>,
    /// The most frames the buffer holds, below its sequence's size, as a decoder asked
    /// ([`Dpb::set_most_frames`]).
    most_frames: Option<usize>,
}

impl Dpb {
    /// An empty buffer for the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Holds the buffer to at most `most` frames (never fewer than the sequence's reference
    /// frames), below what its sequence parameter set gives, or lifts that with None: for a
    /// decoder keeping large pictures' memory down. It takes effect from the next picture, and
    /// should only change at an IDR picture, as the buffer's size may.
    pub fn set_most_frames(&mut self, most: Option<usize>) {
        self.most_frames = most;
    }

    /// Begins the picture whose first slice header is `slice`, under `sps`: infers the frames
    /// a gap in `frame_num` leaves out (8.2.5.2, also where the sequence doesn't allow gaps, as
    /// lost pictures leave them), works out its order counts, and gives it a slot. Pictures put
    /// out to make room come in [`Picture::output`].
    ///
    /// Refused: a picture begun before the last one ended, a sequence parameter set whose
    /// buffer differs from the last one's without an IDR picture, counts outside 32 bits, and
    /// a gap that would push out long-term references only.
    pub fn begin_picture(&mut self, sps: &Sps, slice: &SliceHeader) -> Result<Picture, Error> {
        if self.current.is_some() {
            return Err(invalid("a picture begun before the last one ended"));
        }
        let saved = self.clone();
        let result = self.begin(sps, slice);
        if result.is_err() {
            *self = saved;
        }
        result
    }

    fn begin(&mut self, sps: &Sps, slice: &SliceHeader) -> Result<Picture, Error> {
        let mut params = Params::new(sps);
        if let Some(most) = self.most_frames {
            params.frames = params.frames.min(most.max(params.references));
        }
        let structure = Structure::of(slice);
        let mut output = Vec::new();
        let paired = self.pairs_with(slice, structure);
        if paired.is_none() {
            self.finish_first_field(&mut output);
        }
        self.first_field = None;
        if slice.idr {
            self.midway = false;
        } else if self.prev_ref_frame_num.is_none() && self.stored().next().is_none() {
            self.midway = true;
        }
        self.activate(slice, params, &mut output)?;
        if paired.is_none()
            && !slice.idr
            && let Some(prev) = self.prev_ref_frame_num
            && slice.frame_num != prev
            && slice.frame_num != (prev + 1) % params.max_frame_num
        {
            self.fill_gap(sps, slice.frame_num, prev, &params, &mut output)?;
        }
        let order = self.counts.next(sps, slice)?;
        let slot = match paired {
            Some(slot) => slot,
            None => self
                .free_slot(&params)
                .ok_or(invalid("no free slot for a picture"))?,
        };
        let store = match self.stores.get_mut(slot) {
            Some(Some(first)) if paired.is_some() => first,
            Some(entry) => entry.insert(Store::new(slice.frame_num, slice.nal_ref_idc != 0)),
            None => return Err(invalid("no free slot for a picture")),
        };
        store.set_order(structure.parity(), order);
        self.current = Some(Current {
            slot,
            structure,
            second_field: paired.is_some(),
            idr: slice.idr,
            reference: slice.nal_ref_idc != 0,
            frame_num: slice.frame_num,
            order,
            marking: slice.dec_ref_pic_marking.clone(),
            params,
        });
        Ok(Picture {
            slot: store::slot_number(slot),
            structure,
            second_field: paired.is_some(),
            order,
            references: if slice.idr {
                Vec::new()
            } else {
                self.references()
            },
            output,
        })
    }

    /// Takes `params` as the sequence's at an IDR picture, emptying the buffer: without output
    /// where the picture sets `no_output_of_prior_pics_flag`, and after putting out the pictures
    /// waiting, into `output`, where only the picture's size, its bit depth or the buffer's size
    /// changed. C.4.4 has the HRD infer the flag there, but its note asks decoders to handle such
    /// changes more gracefully, and a joined stream would lose its last frames. Elsewhere they
    /// must be the sequence's.
    fn activate(
        &mut self,
        slice: &SliceHeader,
        params: Params,
        output: &mut Vec<Output>,
    ) -> Result<(), Error> {
        match self.active {
            _ if slice.idr => {
                let no_output = matches!(
                    slice.dec_ref_pic_marking,
                    Some(RefPicMarking::Idr {
                        no_output_of_prior_pics: true,
                        ..
                    })
                );
                let changed = self.active.is_some_and(|a| {
                    a.frames != params.frames || a.size != params.size || a.depth != params.depth
                });
                if changed && !no_output {
                    while self.bump(output).is_ok() {}
                }
                if no_output || changed {
                    self.stores = [None; MOST_SLOTS];
                }
                self.active = Some(params);
            }
            None => self.active = Some(params),
            Some(active) if active != params => {
                return Err(invalid(
                    "a sequence parameter set changing the buffer without an IDR picture",
                ));
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// The slot of the first field `slice` makes a complementary field pair with (3.36 and
    /// 3.37): the last picture, a lone field of the other parity with the same `frame_num`,
    /// both reference fields (the second not IDR and without operation 5) or neither.
    fn pairs_with(&self, slice: &SliceHeader, structure: Structure) -> Option<usize> {
        let slot = self.first_field?;
        let first = self.stores.get(slot)?.as_ref()?;
        let parity = structure.parity()?;
        let reference = slice.nal_ref_idc != 0;
        let other = first.field(!parity);
        let paired = other.decoded
            && !first.field(parity).decoded
            && first.frame_num == slice.frame_num
            && first.reference == reference
            && !(reference && (slice.idr || slice.resets_counts()));
        paired.then_some(slot)
    }

    /// Ends the picture begun: marks it and the stored pictures (8.2.5), takes out those no
    /// longer needed, and stores it (C.4.4 and C.4.5), giving the pictures put out, in order.
    ///
    /// Refused, and the picture dropped: no picture begun; memory management operations
    /// naming pictures that aren't stored as they say (but for ones before the stream's start),
    /// or long-term indices past the most the stream allows; more reference frames than
    /// `max_num_ref_frames`; a buffer too full of reference pictures to store it.
    pub fn end_picture(&mut self) -> Result<Vec<Output>, Error> {
        let Some(current) = self.current.take() else {
            return Err(invalid("a picture ended without being begun"));
        };
        let saved = self.clone();
        let result = self.end(&current);
        if result.is_err() {
            *self = saved;
            self.drop_current(&current);
        }
        result
    }

    fn end(&mut self, current: &Current) -> Result<Vec<Output>, Error> {
        let mut output = Vec::new();
        let field = current.structure.parity();
        if let Some(store) = self.store_mut(current.slot) {
            store.set_decoded(field);
        }
        if current.reference {
            self.mark(current)?;
        }
        let resets = current.resets();
        self.midway &= !resets;
        if resets && let Some(store) = self.store_mut(current.slot) {
            store.frame_num = 0;
            store.set_order(field, current.order.after_reset());
        }
        self.remove_unused(Some(current.slot));
        if current.idr || resets {
            self.bump_all(current.slot, &mut output);
        }
        self.store_current(current, &mut output)?;
        if current.reference {
            self.prev_ref_frame_num = Some(if resets { 0 } else { current.frame_num });
        }
        if field.is_some() && !current.second_field {
            self.first_field = Some(current.slot);
        }
        Ok(output)
    }

    /// Takes a picture whose end failed back out of its slot.
    fn drop_current(&mut self, current: &Current) {
        let slot = self.stores.get_mut(current.slot);
        match (slot, current.second_field) {
            (Some(Some(store)), true) => {
                store.clear_field(current.structure.parity());
                self.first_field = Some(current.slot);
            }
            (Some(entry), false) => *entry = None,
            _ => {}
        }
    }

    /// Puts out every picture still waiting, in order, at the end of the stream, and empties
    /// the buffer; a picture begun and not ended is dropped. The next picture starts afresh,
    /// as a stream's first does.
    pub fn flush(&mut self) -> Vec<Output> {
        if let Some(current) = self.current.take() {
            self.drop_current(&current);
        }
        let mut output = Vec::new();
        self.finish_first_field(&mut output);
        while self.bump(&mut output).is_ok() {}
        *self = Self::default();
        output
    }

    /// Every stored picture with a field used for reference.
    fn references(&self) -> Vec<Reference> {
        self.stored()
            .filter(|(_, s)| s.is_reference())
            .map(|(slot, s)| s.reference_at(slot))
            .collect()
    }
}

#[cfg(test)]
mod tests;
