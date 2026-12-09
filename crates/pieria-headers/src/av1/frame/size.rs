//! A frame's size and references: `frame_size( )`, `superres_params( )`, `render_size( )`,
//! `frame_size_with_refs( )` and the reference selection of an inter frame, with the set frame
//! refs process (AV1 specification 5.9.5 to 5.9.8, 6.8.4 to 6.8.7, and 7.8).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::{f8, f16, f32};
use super::super::refs::{NUM_REF_FRAMES, REFS_PER_FRAME};
use super::{Context, FrameHeader};
use crate::invalid;

/// `SUPERRES_NUM`: the upscaled width's share of eight.
const SUPERRES_NUM: u32 = 8;
/// `SUPERRES_DENOM_MIN`.
const SUPERRES_DENOM_MIN: u8 = 9;

/// The size of a frame as decoded, after superres upscaling, and as meant to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameSize {
    /// `found_ref`: which of the references (0 for `LAST_FRAME`) the size was taken from, if
    /// `frame_size_with_refs( )` took it from one.
    pub found_ref: Option<u8>,
    /// `use_superres`.
    pub use_superres: bool,
    /// `coded_denom`, 0 without superres.
    pub coded_denom: u8,
    /// `SuperresDenom`: 8 without superres, else 9 to 16.
    pub superres_denom: u8,
    /// `FrameWidth`: the width decoded, before upscaling.
    pub frame_width: u32,
    /// `FrameHeight`.
    pub frame_height: u32,
    /// `UpscaledWidth`: the width after superres upscaling, `frame_width_minus_1` + 1 when sent.
    pub upscaled_width: u32,
    /// `render_and_frame_size_different`.
    pub render_and_frame_size_different: bool,
    /// `RenderWidth`.
    pub render_width: u32,
    /// `RenderHeight`.
    pub render_height: u32,
    /// `MiCols`: 4x4 block columns.
    pub mi_cols: u32,
    /// `MiRows`: 4x4 block rows.
    pub mi_rows: u32,
}

/// The size of an intra frame, and `allow_intrabc`.
pub(super) fn intra(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    frame_size(r, h, cx)?;
    render_size(r, h)?;
    if h.allow_screen_content_tools && h.size.upscaled_width == h.size.frame_width {
        h.allow_intrabc = r.read_bit()?;
    }
    Ok(())
}

/// The references of an inter frame, its size, and the fields up to `use_ref_frame_mvs`, with
/// the order hints and sign biases they give.
pub(super) fn inter(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    let seq = cx.seq;
    if seq.enable_order_hint {
        h.frame_refs_short_signaling = r.read_bit()?;
        if h.frame_refs_short_signaling {
            h.last_frame_idx = f8(r, 3)?;
            h.gold_frame_idx = f8(r, 3)?;
            h.ref_frame_idx = set_frame_refs(h, cx)?;
        }
    }
    references(r, h, cx)?;
    if h.frame_size_override_flag && !h.error_resilient_mode {
        with_refs(r, h, cx)?;
    } else {
        frame_size(r, h, cx)?;
        render_size(r, h)?;
    }
    scaling(h, cx)?;
    h.allow_high_precision_mv = !h.force_integer_mv && r.read_bit()?;
    h.is_filter_switchable = r.read_bit()?;
    h.interpolation_filter = if h.is_filter_switchable { 4 } else { f8(r, 2)? };
    h.is_motion_mode_switchable = r.read_bit()?;
    h.use_ref_frame_mvs = !h.error_resilient_mode && seq.enable_ref_frame_mvs && r.read_bit()?;
    for (i, &idx) in h.ref_frame_idx.iter().enumerate() {
        let hint = hint(cx, idx);
        if let (Some(o), Some(b)) = (
            h.order_hints.get_mut(i + 1),
            h.ref_frame_sign_bias.get_mut(i + 1),
        ) {
            *o = hint;
            *b = seq.enable_order_hint && cx.relative_dist(hint, h.order_hint) > 0;
        }
    }
    Ok(())
}

/// `RefOrderHint[ idx ]` as this header has it.
pub(super) fn hint(cx: &Context<'_>, idx: u8) -> u8 {
    cx.hints.get(usize::from(idx)).copied().unwrap_or_default()
}

/// The `ref_frame_idx` loop, with frame IDs: each reference must name a valid slot.
fn references(r: &mut BitReader<'_>, h: &mut FrameHeader, cx: &Context<'_>) -> Result<(), Error> {
    let seq = cx.seq;
    let id_len = seq.frame_id_bits();
    for i in 0..REFS_PER_FRAME {
        if !h.frame_refs_short_signaling
            && let Some(idx) = h.ref_frame_idx.get_mut(i)
        {
            *idx = f8(r, 3)?;
        }
        let idx = h.ref_frame_idx.get(i).copied().unwrap_or(0);
        if !h.ref_valid.get(usize::from(idx)).copied().unwrap_or(false) {
            return Err(invalid("a reference to a slot without a valid frame"));
        }
        let slot = cx.refs.slot(idx);
        let c = &seq.color_config;
        if (slot.bit_depth, slot.subsampling_x, slot.subsampling_y)
            != (c.bit_depth(), c.subsampling_x, c.subsampling_y)
        {
            return Err(invalid(
                "a reference frame of another bit depth or subsampling",
            ));
        }
        if seq.frame_id_numbers_present {
            let n = u32::from(seq.delta_frame_id_length_minus_2) + 2;
            let delta = f32(r, n)?;
            let expected = (u64::from(h.current_frame_id) + (1u64 << id_len)
                - (u64::from(delta) + 1))
                % (1u64 << id_len);
            let expected = u32::try_from(expected).unwrap_or(0);
            if expected != cx.refs.slot(idx).frame_id {
                return Err(invalid("a reference whose frame ID isn't the one expected"));
            }
            if let (Some(d), Some(e)) = (
                h.delta_frame_id_minus_1.get_mut(i),
                h.expected_frame_id.get_mut(i + 1),
            ) {
                (*d, *e) = (delta, expected);
            }
        }
    }
    Ok(())
}

/// `frame_size( )`, with `superres_params( )` and `compute_image_size( )`.
fn frame_size(r: &mut BitReader<'_>, h: &mut FrameHeader, cx: &Context<'_>) -> Result<(), Error> {
    let seq = cx.seq;
    let (width, height) = if h.frame_size_override_flag {
        let w = f16(r, u32::from(seq.frame_width_bits_minus_1) + 1)?;
        let ht = f16(r, u32::from(seq.frame_height_bits_minus_1) + 1)?;
        if w > seq.max_frame_width_minus_1 || ht > seq.max_frame_height_minus_1 {
            return Err(invalid("a frame larger than its sequence's largest"));
        }
        (w, ht)
    } else {
        (seq.max_frame_width_minus_1, seq.max_frame_height_minus_1)
    };
    h.size.frame_width = u32::from(width) + 1;
    h.size.frame_height = u32::from(height) + 1;
    superres(r, h, cx)
}

/// `superres_params( )` and `compute_image_size( )`, from `FrameWidth` as `UpscaledWidth`.
fn superres(r: &mut BitReader<'_>, h: &mut FrameHeader, cx: &Context<'_>) -> Result<(), Error> {
    let s = &mut h.size;
    s.use_superres = cx.seq.enable_superres && r.read_bit()?;
    s.superres_denom = if s.use_superres {
        s.coded_denom = f8(r, 3)?;
        s.coded_denom + SUPERRES_DENOM_MIN
    } else {
        8
    };
    s.upscaled_width = s.frame_width;
    let denom = u32::from(s.superres_denom);
    s.frame_width = (s.upscaled_width * SUPERRES_NUM + denom / 2) / denom;
    s.mi_cols = 2 * ((s.frame_width + 7) >> 3);
    s.mi_rows = 2 * ((s.frame_height + 7) >> 3);
    Ok(())
}

/// `render_size( )`.
fn render_size(r: &mut BitReader<'_>, h: &mut FrameHeader) -> Result<(), Error> {
    let s = &mut h.size;
    s.render_and_frame_size_different = r.read_bit()?;
    if s.render_and_frame_size_different {
        s.render_width = f32(r, 16)? + 1;
        s.render_height = f32(r, 16)? + 1;
    } else {
        s.render_width = s.upscaled_width;
        s.render_height = s.frame_height;
    }
    Ok(())
}

/// `frame_size_with_refs( )`.
fn with_refs(r: &mut BitReader<'_>, h: &mut FrameHeader, cx: &Context<'_>) -> Result<(), Error> {
    for i in 0..REFS_PER_FRAME {
        if r.read_bit()? {
            let idx = h.ref_frame_idx.get(i).copied().unwrap_or(0);
            let slot = cx.refs.slot(idx);
            let s = &mut h.size;
            s.found_ref = u8::try_from(i).ok();
            s.frame_width = slot.upscaled_width;
            s.frame_height = slot.frame_height;
            s.render_width = slot.render_width;
            s.render_height = slot.render_height;
            let seq = cx.seq;
            if s.frame_width > u32::from(seq.max_frame_width_minus_1) + 1
                || s.frame_height > u32::from(seq.max_frame_height_minus_1) + 1
            {
                return Err(invalid("a frame larger than its sequence's largest"));
            }
            return superres(r, h, cx);
        }
    }
    frame_size(r, h, cx)?;
    render_size(r, h)
}

/// The limits 6.8.6 puts on an inter frame's size against each reference's: at most twice as
/// large and at most sixteen times as small.
fn scaling(h: &FrameHeader, cx: &Context<'_>) -> Result<(), Error> {
    let s = &h.size;
    for &idx in &h.ref_frame_idx {
        let slot = cx.refs.slot(idx);
        let ok = 2 * s.frame_width >= slot.upscaled_width
            && 2 * s.frame_height >= slot.frame_height
            && s.frame_width <= 16 * slot.upscaled_width
            && s.frame_height <= 16 * slot.frame_height;
        if !ok {
            return Err(invalid("a reference frame too different in size to scale"));
        }
    }
    Ok(())
}

/// The set frame refs process (7.8): every reference from `last_frame_idx`, `gold_frame_idx`
/// and the slots' order hints.
fn set_frame_refs(h: &FrameHeader, cx: &Context<'_>) -> Result<[u8; REFS_PER_FRAME], Error> {
    let mut refs: [Option<u8>; REFS_PER_FRAME] = [None; REFS_PER_FRAME];
    let mut used = [false; NUM_REF_FRAMES];
    let cur = 1i32 << (cx.seq.order_hint_bits().max(1) - 1);
    let shifted: [i32; NUM_REF_FRAMES] = cx
        .hints
        .map(|hint| cur + cx.relative_dist(hint, h.order_hint));
    for (slot, at) in [(h.last_frame_idx, 0), (h.gold_frame_idx, 3)] {
        let hint = shifted.get(usize::from(slot)).copied().unwrap_or(cur);
        if hint >= cur {
            return Err(invalid(
                "short signaling of a reference that isn't before the frame",
            ));
        }
        set(&mut refs, &mut used, at, Some(slot));
    }
    // ALTREF_FRAME is the latest backward reference, then BWDREF_FRAME and ALTREF2_FRAME the
    // earliest ones left.
    let latest_backward = find(&shifted, &used, |hint| hint >= cur, |a, b| a >= b);
    set(&mut refs, &mut used, 6, latest_backward);
    for at in [4, 5] {
        let earliest_backward = find(&shifted, &used, |hint| hint >= cur, |a, b| a < b);
        set(&mut refs, &mut used, at, earliest_backward);
    }
    // LAST2_FRAME, LAST3_FRAME, BWDREF_FRAME, ALTREF2_FRAME, ALTREF_FRAME: the latest forward
    // references left, in that order.
    for at in [1, 2, 4, 5, 6] {
        if refs.get(at).copied().flatten().is_none() {
            let latest_forward = find(&shifted, &used, |hint| hint < cur, |a, b| a >= b);
            set(&mut refs, &mut used, at, latest_forward);
        }
    }
    let earliest = find(&shifted, &[false; NUM_REF_FRAMES], |_| true, |a, b| a < b).unwrap_or(0);
    Ok(refs.map(|r| r.unwrap_or(earliest)))
}

/// Puts `slot`, if found, at reference `at` and marks it used.
fn set(refs: &mut [Option<u8>], used: &mut [bool], at: usize, slot: Option<u8>) {
    if let Some(slot) = slot {
        if let Some(r) = refs.get_mut(at) {
            *r = Some(slot);
        }
        if let Some(u) = used.get_mut(usize::from(slot)) {
            *u = true;
        }
    }
}

/// The first unused slot whose shifted hint passes `keep` and that `better` prefers over the
/// one found so far (7.8's `find_latest_backward` and its siblings).
fn find(
    shifted: &[i32],
    used: &[bool],
    keep: impl Fn(i32) -> bool,
    better: impl Fn(i32, i32) -> bool,
) -> Option<u8> {
    let mut found: Option<(u8, i32)> = None;
    for (i, (&hint, &u)) in shifted.iter().zip(used).enumerate() {
        if !u && keep(hint) && found.is_none_or(|(_, best)| better(hint, best)) {
            found = u8::try_from(i).ok().map(|i| (i, hint));
        }
    }
    found.map(|(i, _)| i)
}
