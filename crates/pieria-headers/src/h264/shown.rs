//! Whether an H.264 picture is shown as a whole frame or as fields one after the other: its picture
//! timing SEI message's `pic_struct`, or what clause D.2.3 infers without one. A sequence that may
//! hold fields can hold nothing but whole frames, as film coded for a broadcast does. One coded as
//! frames or fields by the macroblock pair, which says nothing else, is taken to hold fields, as
//! ffprobe has it: nothing else in its headers tells the frames coded that way from whole ones.

use pieria_bits::BitReader;
use pieria_core::Limits;

use super::{
    PicOrderCntState, Vui, parse_picture, parse_sequence, parse_slice_header, picture_ids,
    slice_pps_id,
};
use crate::hdr::sei_messages;
use crate::nal::rbsp;

/// The SEI payload type of a picture timing message.
const PIC_TIMING: u64 = 1;

/// Whether the first picture in `units` is shown as fields one after the other. `units` are whole
/// NAL units in the stream's order, the parameter sets the picture names among those before it.
/// None where they don't say: no picture, or parameter sets missing or unreadable.
pub fn shown_as_fields<'a>(units: impl IntoIterator<Item = &'a [u8]>) -> Option<bool> {
    let mut before = Vec::new();
    let slice = units.into_iter().find(|unit| {
        let slice = matches!(kind(unit), Some(1 | 5));
        if !slice {
            before.push(*unit);
        }
        slice
    })?;
    let limits = Limits::default();
    // The last set sent with an ID is the one in force.
    let last = |of: u8, ids: &dyn Fn(&[u8]) -> bool| {
        let mut sets = before.iter().rev().filter(move |u| kind(u) == Some(of));
        sets.find(|u| ids(u)).copied()
    };
    let id = slice_pps_id(slice).ok()?;
    let pps = last(8, &|u| picture_ids(u).is_ok_and(|(own, _)| own == id))?;
    let (_, sequence) = picture_ids(pps).ok()?;
    let sps = last(7, &|u| {
        parse_sequence(u, &limits).is_ok_and(|s| s.seq_parameter_set_id == sequence)
    })?;
    let sps = parse_sequence(sps, &limits).ok()?;
    if sps.frame_mbs_only {
        return Some(false);
    }
    let said = before.iter().filter(|u| kind(u) == Some(6));
    match said
        .filter_map(|u| structure(u.get(1..)?, sps.vui.as_ref()?))
        .next()
    {
        Some(0 | 7 | 8) => return Some(false),
        Some(1..=6) => return Some(true),
        _ => {}
    }
    let pps = parse_picture(pps, &sps, &limits).ok()?;
    let slice = parse_slice_header(slice, &sps, &pps, &limits).ok()?;
    if slice.field_pic {
        return Some(true);
    }
    if sps.mb_adaptive_frame_field {
        return Some(true);
    }
    let counts = PicOrderCntState::new().next(&sps, &slice).ok()?;
    Some(counts.top != counts.bottom)
}

/// The type of the NAL unit `unit`.
fn kind(unit: &[u8]) -> Option<u8> {
    unit.first().map(|header| header & 0x1F)
}

/// The `pic_struct` of the picture timing message in an SEI NAL unit's payload, if it holds one.
fn structure(payload: &[u8], vui: &Vui) -> Option<u64> {
    if !vui.pic_struct_present {
        return None;
    }
    let data = rbsp(payload);
    let (_, message) = sei_messages(&data).find(|(kind, _)| *kind == PIC_TIMING)?;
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
