//! A frame's place among the frames of a stream with order hints, where frames are coded in
//! another order than they are shown: a frame between two others is coded after both and
//! predicts from both, and one coded ahead of its turn is hidden until a later temporal unit
//! shows it (`show_existing_frame`). What a frame's header says of this is here.

use crate::bits::BitWriter;
use crate::obu::{self, kind};

/// `OrderHintBits`: order hints count frames modulo 128, far more than any frame lies from
/// one it predicts from.
pub(crate) const HINT_BITS: u32 = 7;

/// What a frame's header says of its place among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Order {
    /// `order_hint`: the frame's number in shown order, modulo `1 << HINT_BITS`.
    pub(crate) hint: u8,
    /// `show_frame`; a frame that isn't shown is `showable_frame`.
    pub(crate) show: bool,
    /// `refresh_frame_flags` of an inter frame.
    pub(crate) refresh: u8,
    /// `ref_frame_idx`: the slot each of the seven reference names stands for. The first four
    /// (`LAST_FRAME` to `GOLDEN_FRAME`) name the frame shown before, the last three
    /// (`BWDREF_FRAME` to `ALTREF_FRAME`) the frame shown after, or the same one again.
    pub(crate) slots: [u8; 7],
    /// `primary_ref_frame`: the reference name whose frame's CDFs are loaded, if any.
    pub(crate) primary: Option<u8>,
    /// Whether the last three reference names stand for a frame shown after this one: blocks
    /// may then predict from it or from both (`reference_select`).
    pub(crate) two: bool,
    /// `skip_mode_present`, in a frame with one on each side: a block may take both, each
    /// moved as the blocks around it were, with nothing more coded.
    pub(crate) skip_mode: bool,
}

impl Order {
    /// The first bits of the uncompressed header (5.9.2), up to `primary_ref_frame`'s place,
    /// of a key frame or an `inter` frame.
    pub(crate) fn start(&self, inter: bool, w: &mut BitWriter) {
        w.flag(false); // show_existing_frame
        w.f(2, u32::from(inter)); // frame_type
        w.flag(self.show); // show_frame
        if !self.show {
            w.flag(true); // showable_frame
        }
        if inter || !self.show {
            w.flag(false); // error_resilient_mode
        }
        w.flag(false); // disable_cdf_update
        w.flag(false); // frame_size_override_flag
        w.f(HINT_BITS, u32::from(self.hint)); // order_hint
    }

    /// `primary_ref_frame` to `ref_frame_idx` of an inter frame.
    pub(crate) fn references(&self, w: &mut BitWriter) {
        w.f(3, self.primary.map_or(7, u32::from)); // primary_ref_frame, or PRIMARY_REF_NONE
        w.f(8, u32::from(self.refresh)); // refresh_frame_flags
        w.flag(false); // frame_refs_short_signaling
        for slot in self.slots {
            w.f(3, u32::from(slot)); // ref_frame_idx[ i ]
        }
    }

    /// `frame_reference_mode( )` and `skip_mode_params( )` of an inter frame: with a frame on
    /// each side skip mode is allowed.
    pub(crate) fn reference_mode(&self, w: &mut BitWriter) {
        w.flag(self.two); // reference_select
        if self.two {
            w.flag(self.skip_mode); // skip_mode_present
        }
    }
}

/// A frame header OBU that shows the frame in `slot` (`show_existing_frame`), which was coded
/// earlier and not shown.
pub(crate) fn show_existing(slot: u8, out: &mut Vec<u8>) {
    let mut w = BitWriter::new();
    w.flag(true); // show_existing_frame
    w.f(3, u32::from(slot)); // frame_to_show_map_idx
    w.trailing_bits();
    obu::obu(kind::FRAME_HEADER, &w.into_bytes(), out);
}
