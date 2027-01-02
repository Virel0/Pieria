//! Whether an H.264 picture is shown as a whole frame or as fields one after the other: its picture
//! timing SEI message's `pic_struct`, or what clause D.2.3 infers without one. A sequence that may
//! hold fields can hold nothing but whole frames, as film coded for a broadcast does. One coded as
//! frames or fields by the macroblock pair, which says nothing else, is taken to hold fields, as
//! ffprobe has it: nothing else in its headers tells the frames coded that way from whole ones.

use std::collections::BTreeMap;

use pieria_bits::BitReader;
use pieria_core::Limits;

use super::{
    PicOrderCntState, Sps, Vui, parse_picture, parse_sequence, parse_slice_header, picture_ids,
    slice_pps_id,
};
use crate::hdr::sei_messages;
use crate::nal::rbsp;

/// The SEI payload type of a picture timing message.
const PIC_TIMING: u64 = 1;

/// How a picture is shown: as a whole frame, or as fields one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// A frame, both of whose fields are of one moment.
    Whole,
    /// Fields, the one of the top line first.
    TopFirst,
    /// Fields, the other one first.
    BottomFirst,
}

impl Shown {
    fn fields(top_first: bool) -> Self {
        match top_first {
            true => Self::TopFirst,
            false => Self::BottomFirst,
        }
    }
}

/// What a stream's units say of how its pictures are shown, as they go by.
#[derive(Debug, Clone, Default)]
pub struct Structures {
    /// The parameter sets in force, by ID: pictures' as they came, as reading one takes its
    /// sequence's.
    sequences: BTreeMap<u32, Sps>,
    pictures: BTreeMap<u32, (u32, Vec<u8>)>,
    /// The start of the picture timing message that came since the last slice.
    timing: Option<Vec<u8>>,
}

/// The bytes kept of a picture timing message: two delays of 32 bits at most, then `pic_struct`.
const TIMING: usize = 9;

impl Structures {
    /// Takes the stream's next NAL unit. Says how the picture it belongs to is shown if it is a slice,
    /// and the units so far tell.
    pub fn take(&mut self, unit: &[u8], limits: &Limits) -> Option<Shown> {
        match kind(unit)? {
            1 | 5 => {
                let timing = self.timing.take();
                return self.slice(unit, timing.as_deref(), limits);
            }
            6 if self.timing.is_none() => {
                let data = rbsp(unit.get(1..)?);
                let (_, message) = sei_messages(&data).find(|(kind, _)| *kind == PIC_TIMING)?;
                self.timing = Some(message.iter().take(TIMING).copied().collect());
            }
            7 => {
                let sps = parse_sequence(unit, limits).ok()?;
                self.sequences
                    .insert(u32::from(sps.seq_parameter_set_id), sps);
            }
            8 => {
                let (own, sequence) = picture_ids(unit).ok()?;
                self.pictures
                    .insert(u32::from(own), (u32::from(sequence), unit.to_vec()));
            }
            _ => {}
        }
        None
    }

    /// How the picture of `slice` is shown, `timing` being the start of its picture timing message.
    fn slice(&self, slice: &[u8], timing: Option<&[u8]>, limits: &Limits) -> Option<Shown> {
        let id = u32::from(slice_pps_id(slice).ok()?);
        let (sequence, pps) = self.pictures.get(&id)?;
        let sps = self.sequences.get(sequence)?;
        if sps.frame_mbs_only {
            return Some(Shown::Whole);
        }
        let said = timing.zip(sps.vui.as_ref());
        match said.and_then(|(message, vui)| structure(message, vui)) {
            Some(0 | 7 | 8) => return Some(Shown::Whole),
            // A top field, or a top, a bottom and perhaps the top one again (table D-1).
            Some(1 | 3 | 5) => return Some(Shown::TopFirst),
            Some(2 | 4 | 6) => return Some(Shown::BottomFirst),
            _ => {}
        }
        let pps = parse_picture(pps, sps, limits).ok()?;
        let slice = parse_slice_header(slice, sps, &pps, limits).ok()?;
        if slice.field_pic {
            return Some(Shown::fields(!slice.bottom_field));
        }
        let counts = PicOrderCntState::new().next(sps, &slice);
        let counts = counts.map(|counts| (counts.top, counts.bottom));
        if sps.mb_adaptive_frame_field {
            return Some(Shown::fields(
                counts.map_or(true, |(top, bottom)| top <= bottom),
            ));
        }
        let (top, bottom) = counts.ok()?;
        Some(match top == bottom {
            true => Shown::Whole,
            false => Shown::fields(top < bottom),
        })
    }
}

/// Whether the first picture in `units` is shown as fields one after the other. `units` are whole
/// NAL units in the stream's order, the parameter sets the picture names among those before it.
/// None where they don't say: no picture, or parameter sets missing or unreadable.
pub fn shown_as_fields<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Option<bool> {
    let limits = Limits::default();
    let mut structures = Structures::default();
    for unit in units {
        let shown = structures.take(unit, &limits);
        if matches!(kind(unit), Some(1 | 5)) {
            return shown.map(|shown| shown != Shown::Whole);
        }
    }
    None
}

/// The type of the NAL unit `unit`.
fn kind(unit: &[u8]) -> Option<u8> {
    unit.first().map(|header| header & 0x1F)
}

/// The `pic_struct` of the picture timing message `message`, if the sequence's messages have one.
fn structure(message: &[u8], vui: &Vui) -> Option<u64> {
    if !vui.pic_struct_present {
        return None;
    }
    let mut r = BitReader::new(message);
    // Both HRDs give these two lengths the same values where both are there (clause E.2.2).
    if let Some(hrd) = vui.nal_hrd.as_ref().or(vui.vcl_hrd.as_ref()) {
        let lengths = [
            hrd.cpb_removal_delay_length_minus1,
            hrd.dpb_output_delay_length_minus1,
        ];
        for length in lengths {
            r.skip_bits(u64::from(length) + 1).ok()?;
        }
    }
    r.read_bits(4).ok()
}

#[cfg(test)]
mod tests;
