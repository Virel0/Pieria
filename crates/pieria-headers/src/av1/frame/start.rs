//! The start of a frame's uncompressed header (AV1 specification 5.9.2 and 6.8.2): from
//! `show_existing_frame` to `ref_order_hint`, with temporal point info, frame IDs and the
//! reference marking they do.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::{f8, f32};
use super::super::refs::NUM_REF_FRAMES;
use super::super::sequence::{SELECT, SequenceHeader};
use super::{Context, FrameHeader, FrameType};
use crate::invalid;

/// The rest of a header with `show_existing_frame`.
pub(super) fn existing(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    h.show_existing_frame = true;
    h.frame_to_show_map_idx = f8(r, 3)?;
    if cx.seq.frame_presentation_times() {
        h.frame_presentation_time = Some(presentation_time(r, cx.seq)?);
    }
    let slot = cx.refs.slot(h.frame_to_show_map_idx);
    if cx.seq.frame_id_numbers_present {
        h.display_frame_id = f32(r, cx.seq.frame_id_bits())?;
        if h.display_frame_id != slot.frame_id {
            return Err(invalid("a display_frame_id other than the frame shown"));
        }
    }
    if !slot.valid || !slot.showable_frame {
        return Err(invalid(
            "show_existing_frame of a frame that can't be shown",
        ));
    }
    h.frame_type = slot.frame_type;
    if h.frame_type == FrameType::Key {
        h.refresh_frame_flags = 0xFF;
    }
    if cx.seq.film_grain_params_present {
        h.film_grain = slot.film_grain.clone();
    }
    h.show_frame = true;
    Ok(())
}

/// `temporal_point_info( )`.
fn presentation_time(r: &mut BitReader<'_>, seq: &SequenceHeader) -> Result<u32, Error> {
    let n = seq.decoder_model_info.map_or(1, |d| {
        u32::from(d.frame_presentation_time_length_minus_1) + 1
    });
    f32(r, n)
}

/// From `frame_type` to `error_resilient_mode`.
pub(super) fn frame_kind(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    h.frame_type = match f8(r, 2)? {
        0 => FrameType::Key,
        1 => FrameType::Inter,
        2 => FrameType::IntraOnly,
        _ => FrameType::Switch,
    };
    h.show_frame = r.read_bit()?;
    if h.show_frame && seq.frame_presentation_times() {
        h.frame_presentation_time = Some(presentation_time(r, seq)?);
    }
    h.showable_frame = if h.show_frame {
        h.frame_type != FrameType::Key
    } else {
        r.read_bit()?
    };
    h.error_resilient_mode = h.frame_type == FrameType::Switch
        || (h.frame_type == FrameType::Key && h.show_frame)
        || r.read_bit()?;
    Ok(())
}

/// From `disable_cdf_update` to `frame_size_override_flag`, with frame IDs and their marking.
pub(super) fn tools_and_ids(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    let seq = cx.seq;
    h.disable_cdf_update = r.read_bit()?;
    h.allow_screen_content_tools = if seq.seq_force_screen_content_tools == SELECT {
        r.read_bit()?
    } else {
        seq.seq_force_screen_content_tools == 1
    };
    h.force_integer_mv = h.allow_screen_content_tools
        && if seq.seq_force_integer_mv == SELECT {
            r.read_bit()?
        } else {
            seq.seq_force_integer_mv == 1
        };
    if h.is_intra() {
        h.force_integer_mv = true;
    }
    if seq.frame_id_numbers_present {
        let id_len = seq.frame_id_bits();
        if id_len > 16 {
            return Err(invalid("frame IDs of more than 16 bits"));
        }
        h.current_frame_id = f32(r, id_len)?;
        check_frame_id(h, cx, id_len)?;
        mark_ref_frames(h, cx, id_len);
    }
    h.frame_size_override_flag = match h.frame_type {
        FrameType::Switch => true,
        _ => !seq.reduced_still_picture_header && r.read_bit()?,
    };
    Ok(())
}

/// The conditions 6.8.2 puts on `current_frame_id` against `PrevFrameID`.
fn check_frame_id(h: &FrameHeader, cx: &Context<'_>, id_len: u32) -> Result<(), Error> {
    let Some(prev) = cx.refs.prev_frame_id else {
        return Ok(());
    };
    if h.frame_type == FrameType::Key && h.show_frame {
        return Ok(());
    }
    // PrevFrameID may come from slots another sequence header filled, with longer frame IDs,
    // so the difference is worked out wide and may come out of range.
    let (current, prev) = (i64::from(h.current_frame_id), i64::from(prev));
    let diff = if current > prev {
        current - prev
    } else {
        (1i64 << id_len) + current - prev
    };
    if diff <= 0 || diff >= 1i64 << (id_len - 1) {
        return Err(invalid("a current_frame_id too far from the last one"));
    }
    Ok(())
}

/// `mark_ref_frames( idLen )` (5.9.4).
fn mark_ref_frames(h: &mut FrameHeader, cx: &Context<'_>, id_len: u32) {
    let diff_len = u32::from(cx.seq.delta_frame_id_length_minus_2) + 2;
    let current = i64::from(h.current_frame_id);
    let window = 1i64 << diff_len;
    for (valid, slot) in h.ref_valid.iter_mut().zip(&cx.refs.slots) {
        let id = i64::from(slot.frame_id);
        let stale = if current > window {
            id > current || id < current - window
        } else {
            id > current && id < (1i64 << id_len) + current - window
        };
        if stale {
            *valid = false;
        }
    }
}

/// From `order_hint` to `ref_order_hint`.
pub(super) fn order_and_refresh(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &mut Context<'_>,
) -> Result<(), Error> {
    let seq = cx.seq;
    h.order_hint = f8(r, seq.order_hint_bits())?;
    if !h.is_intra() && !h.error_resilient_mode {
        h.primary_ref_frame = f8(r, 3)?;
    }
    if let Some(d) = seq.decoder_model_info {
        h.buffer_removal_time_present = r.read_bit()?;
        if h.buffer_removal_time_present {
            let n = u32::from(d.buffer_removal_time_length_minus_1) + 1;
            for p in &seq.operating_points {
                let idc = p.operating_point_idc;
                let in_temporal = (idc >> h.temporal_id) & 1 == 1;
                let in_spatial = (idc >> (u32::from(h.spatial_id) + 8)) & 1 == 1;
                let sent = p.operating_parameters_info.is_some()
                    && (idc == 0 || (in_temporal && in_spatial));
                let time = if sent { Some(f32(r, n)?) } else { None };
                h.buffer_removal_time.push(time);
            }
        }
    }
    h.refresh_frame_flags =
        if h.frame_type == FrameType::Switch || (h.frame_type == FrameType::Key && h.show_frame) {
            0xFF
        } else {
            f8(r, 8)?
        };
    if h.frame_type == FrameType::IntraOnly && h.refresh_frame_flags == 0xFF {
        return Err(invalid("an intra-only frame refreshing every slot"));
    }
    let reads_hints = !h.is_intra() || h.refresh_frame_flags != 0xFF;
    if reads_hints && h.error_resilient_mode && seq.enable_order_hint {
        let mut sent = [0; NUM_REF_FRAMES];
        for (i, hint) in sent.iter_mut().enumerate() {
            *hint = f8(r, seq.order_hint_bits())?;
            if let (Some(valid), Some(now)) = (h.ref_valid.get_mut(i), cx.hints.get_mut(i))
                && *hint != *now
            {
                *valid = false;
                *now = *hint;
            }
        }
        h.ref_order_hint = Some(sent);
    }
    Ok(())
}
