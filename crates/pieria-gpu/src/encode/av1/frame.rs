//! Each AV1 frame's plan, and the check every frame passes before its structures are recorded.
//!
//! A segment's first frame is a key frame, shown, refreshing all eight reference frames, and
//! reconstructed into DPB slot 0. Each later frame is an inter frame predicted from the key
//! frame alone: every one of its seven references names it (`ref_frame_idx` all 0, the reference
//! frames all holding it), each name the driver takes is bound to slot 0, and the frame refreshes
//! no reference frame, so it is never read again; its reconstruction goes to slot 1 and is
//! dropped. On the one driver tried, the reconstructions the encoder kept of inter frames
//! weren't the pictures its own stream decodes to, so a frame predicted from one drifted from
//! what decoders show, while those of key frames were exact
//! (`docs/observations/vulkan-av1-encode.md`). Every inter frame takes its CDFs from the key
//! frame (`primary_ref_frame` 0), the key frame from the defaults.

use super::super::{EncodeError, RateControl};
use super::{Av1Caps, ORDER_HINT_BITS, Tools};

/// `PRIMARY_REF_NONE`.
pub const PRIMARY_REF_NONE: u8 = 7;
/// The DPB slots the session is created with: the key frame's, and one for each inter frame's
/// reconstruction, which nothing reads.
pub const SLOTS: u8 = 2;
/// The key frame's DPB slot.
pub const KEY_SLOT: u8 = 0;

/// One frame's plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Av1Frame {
    /// Whether it's the segment's key frame; the rest are inter frames.
    pub key: bool,
    /// `order_hint`: the frame's place in its segment, its low 8 bits.
    pub order_hint: u8,
    /// `refresh_frame_flags`: all eight for the key frame, none for an inter frame.
    pub refresh_frame_flags: u8,
    /// `primary_ref_frame`: [`PRIMARY_REF_NONE`], or 0 for `LAST_FRAME`.
    pub primary_ref_frame: u8,
    /// `ref_frame_idx`: the reference frame each of the seven names reads.
    pub ref_frame_idx: [i8; 7],
    /// `ref_order_hint`: the order hint of the frame each reference frame holds before this
    /// one.
    pub ref_order_hint: [u8; 8],
    /// The DPB slot each of the seven names is bound to, or -1
    /// (`referenceNameSlotIndices`).
    pub reference_name_slots: [i32; 7],
    /// The DPB slot the frame is reconstructed into.
    pub setup_slot: u8,
    /// The DPB slot of the picture it reads, for an inter frame.
    pub reference_slot: Option<u8>,
    /// The order hint of the picture it reads and whether that's a key frame, for its
    /// reference information.
    pub reference: Option<(u8, bool)>,
}

/// The frame at `position` (from 0) of its segment, binding the key frame to each reference
/// name whose bit `names` sets (bit i for `LAST_FRAME + i`, as `singleReferenceNameMask` gives
/// them).
pub fn frame(position: u32, names: u32) -> Av1Frame {
    let mask = (1u32 << ORDER_HINT_BITS) - 1;
    let key = position == 0;
    let mut reference_name_slots = [-1; 7];
    if !key {
        for (i, slot) in reference_name_slots.iter_mut().enumerate() {
            if names >> i & 1 == 1 {
                *slot = i32::from(KEY_SLOT);
            }
        }
    }
    Av1Frame {
        key,
        order_hint: u8::try_from(position & mask).unwrap_or(0),
        refresh_frame_flags: if key { 0xFF } else { 0 },
        primary_ref_frame: if key { PRIMARY_REF_NONE } else { 0 },
        ref_frame_idx: [0; 7],
        ref_order_hint: [0; 8],
        reference_name_slots,
        setup_slot: if key { KEY_SLOT } else { 1 },
        reference_slot: (!key).then_some(KEY_SLOT),
        reference: (!key).then_some((0, true)),
    }
}

/// Checks `f` against AV1's syntax, the Vulkan specification's rules for an encode, and what
/// the driver answered (`tools`), before any structure is made from it: every slot a session
/// slot, the frame's slot not the one read; `ref_frame_idx` within the eight reference frames;
/// a key frame refreshing every reference frame from no reference and the default CDFs; an
/// inter frame as [`check_inter`] says; and a constant quantizer index (`rate_control`'s) within
/// the driver's range.
pub fn check_frame(
    f: &Av1Frame,
    rate_control: RateControl,
    tools: &Tools,
) -> Result<(), EncodeError> {
    let slots_fit = f.setup_slot < SLOTS
        && f.reference_slot
            .is_none_or(|s| s < SLOTS && s != f.setup_slot);
    if !slots_fit {
        return Err(refuse("a frame planned outside the DPB's slots"));
    }
    if f.ref_frame_idx.iter().any(|&i| !(0..8).contains(&i)) {
        return Err(refuse("a frame planned with a reference frame past eight"));
    }
    if f.key {
        let plain = f.refresh_frame_flags == 0xFF
            && f.primary_ref_frame == PRIMARY_REF_NONE
            && f.reference_slot.is_none()
            && f.reference.is_none()
            && f.reference_name_slots.iter().all(|&s| s < 0);
        if !plain {
            return Err(refuse("a key frame planned with references"));
        }
    } else {
        check_inter(f, &tools.caps)?;
    }
    if let RateControl::ConstantQp(q) = rate_control {
        let q = u32::from(q);
        if q < tools.caps.min_q_index || q > tools.caps.max_q_index {
            return Err(refuse("a quantizer index outside the device's range"));
        }
    }
    Ok(())
}

/// Checks an inter frame: it reads the key frame, and no other picture, through names the
/// driver takes for single reference prediction, each reading a reference frame that holds it
/// (by order hint); at least one name is bound; it refreshes no reference frame; and it takes
/// its CDFs from the defaults or from a bound name.
fn check_inter(f: &Av1Frame, caps: &Av1Caps) -> Result<(), EncodeError> {
    let bad = refuse("an inter frame planned with references the device can't take");
    let (Some(reference), Some((hint, true))) = (f.reference_slot, f.reference) else {
        return Err(bad);
    };
    let mut named = 0u32;
    for (j, &slot) in f.reference_name_slots.iter().enumerate() {
        if slot < 0 {
            continue;
        }
        let held = f
            .ref_frame_idx
            .get(j)
            .and_then(|&v| usize::try_from(v).ok())
            .and_then(|v| f.ref_order_hint.get(v));
        let reads_key = slot == i32::from(reference) && held == Some(&hint);
        if caps.single_reference_name_mask >> j & 1 == 0 || !reads_key {
            return Err(bad);
        }
        named |= 1 << j;
    }
    let primary = f.primary_ref_frame == PRIMARY_REF_NONE || named >> f.primary_ref_frame & 1 == 1;
    if named == 0 || !primary || f.refresh_frame_flags != 0 || caps.max_single_reference_count < 1 {
        return Err(bad);
    }
    Ok(())
}

fn refuse(what: &'static str) -> EncodeError {
    EncodeError::Output(what)
}

#[cfg(test)]
mod tests;
