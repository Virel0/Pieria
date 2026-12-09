//! The frame header's coding parameters between the tiles and global motion: quantization,
//! segmentation, delta quantizer and loop filter parameters, the loop filter, CDEF, loop
//! restoration, transform mode, reference mode and skip mode (AV1 specification 5.9.12 to
//! 5.9.23, and 6.8.10 to 6.8.23).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::{f8, su};
use super::super::sequence::SequenceHeader;
use super::size::hint;
use super::{Context, FrameHeader, PRIMARY_REF_NONE};
use crate::invalid;

/// `loop_filter_ref_deltas` as `setup_past_independence` sets them, by reference frame.
pub(super) const DEFAULT_REF_DELTAS: [i8; 8] = [1, 0, 0, 0, -1, 0, -1, -1];
/// `Segmentation_Feature_Bits`.
const FEATURE_BITS: [u32; 8] = [8, 6, 6, 6, 6, 3, 0, 0];
/// `Segmentation_Feature_Max`.
const FEATURE_MAX: [i16; 8] = [255, 63, 63, 63, 63, 7, 0, 0];
/// `SEG_LVL_REF_FRAME`: features from here on are read before `skip`.
const SEG_LVL_REF_FRAME: usize = 5;
/// `RESTORATION_TILESIZE_MAX`.
const RESTORATION_TILESIZE_MAX: u16 = 256;

/// `quantization_params( )`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quantization {
    /// `base_q_idx`.
    pub base_q_idx: u8,
    /// `DeltaQYDc`.
    pub delta_q_y_dc: i8,
    /// `diff_uv_delta`.
    pub diff_uv_delta: bool,
    /// `DeltaQUDc`.
    pub delta_q_u_dc: i8,
    /// `DeltaQUAc`.
    pub delta_q_u_ac: i8,
    /// `DeltaQVDc`.
    pub delta_q_v_dc: i8,
    /// `DeltaQVAc`.
    pub delta_q_v_ac: i8,
    /// `using_qmatrix`.
    pub using_qmatrix: bool,
    /// `qm_y`.
    pub qm_y: u8,
    /// `qm_u`.
    pub qm_u: u8,
    /// `qm_v`.
    pub qm_v: u8,
}

/// `segmentation_params( )`, with the features kept from the primary reference frame when the
/// header doesn't update them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Segmentation {
    /// `segmentation_enabled`.
    pub segmentation_enabled: bool,
    /// `segmentation_update_map`.
    pub segmentation_update_map: bool,
    /// `segmentation_temporal_update`.
    pub segmentation_temporal_update: bool,
    /// `segmentation_update_data`.
    pub segmentation_update_data: bool,
    /// `FeatureEnabled`, by segment and feature.
    pub feature_enabled: [[bool; 8]; 8],
    /// `FeatureData`, by segment and feature, clipped to each feature's range.
    pub feature_data: [[i16; 8]; 8],
    /// `SegIdPreSkip`.
    pub seg_id_pre_skip: bool,
    /// `LastActiveSegId`.
    pub last_active_seg_id: u8,
}

/// `loop_filter_params( )`, with the deltas kept from the primary reference frame where the
/// header doesn't update them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoopFilter {
    /// `loop_filter_level`: vertical and horizontal luma edges, then U and V.
    pub loop_filter_level: [u8; 4],
    /// `loop_filter_sharpness`.
    pub loop_filter_sharpness: u8,
    /// `loop_filter_delta_enabled`.
    pub loop_filter_delta_enabled: bool,
    /// `loop_filter_delta_update`.
    pub loop_filter_delta_update: bool,
    /// `update_ref_delta`, by reference frame.
    pub update_ref_delta: [bool; 8],
    /// `loop_filter_ref_deltas`, by reference frame.
    pub loop_filter_ref_deltas: [i8; 8],
    /// `update_mode_delta`.
    pub update_mode_delta: [bool; 2],
    /// `loop_filter_mode_deltas`.
    pub loop_filter_mode_deltas: [i8; 2],
}

/// `cdef_params( )`. Secondary strengths hold the values the semantics use: a coded 3 is 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cdef {
    /// `cdef_damping_minus_3`.
    pub cdef_damping_minus_3: u8,
    /// `cdef_bits`.
    pub cdef_bits: u8,
    /// `cdef_y_pri_strength`.
    pub cdef_y_pri_strength: [u8; 8],
    /// `cdef_y_sec_strength`: 0, 1, 2 or 4.
    pub cdef_y_sec_strength: [u8; 8],
    /// `cdef_uv_pri_strength`.
    pub cdef_uv_pri_strength: [u8; 8],
    /// `cdef_uv_sec_strength`: 0, 1, 2 or 4.
    pub cdef_uv_sec_strength: [u8; 8],
}

/// `lr_params( )`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoopRestoration {
    /// `lr_type` of each plane, as coded.
    pub lr_type: [u8; 3],
    /// `FrameRestorationType` of each plane: 0 none, 1 Wiener, 2 self-guided, 3 switchable.
    pub frame_restoration_type: [u8; 3],
    /// `UsesLr`.
    pub uses_lr: bool,
    /// `usesChromaLr`.
    pub uses_chroma_lr: bool,
    /// `lr_unit_shift`, as coded.
    pub lr_unit_shift: bool,
    /// `lr_unit_extra_shift`, as coded.
    pub lr_unit_extra_shift: bool,
    /// `lr_uv_shift`.
    pub lr_uv_shift: bool,
    /// `LoopRestorationSize` of each plane, in samples; 0 without loop restoration.
    pub loop_restoration_size: [u16; 3],
}

/// `quantization_params( )` (5.9.12).
pub(super) fn quantization(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    let c = &seq.color_config;
    let q = &mut h.quantization;
    q.base_q_idx = f8(r, 8)?;
    q.delta_q_y_dc = delta_q(r)?;
    if c.num_planes() > 1 {
        q.diff_uv_delta = c.separate_uv_delta_q && r.read_bit()?;
        q.delta_q_u_dc = delta_q(r)?;
        q.delta_q_u_ac = delta_q(r)?;
        if q.diff_uv_delta {
            q.delta_q_v_dc = delta_q(r)?;
            q.delta_q_v_ac = delta_q(r)?;
        } else {
            (q.delta_q_v_dc, q.delta_q_v_ac) = (q.delta_q_u_dc, q.delta_q_u_ac);
        }
    }
    q.using_qmatrix = r.read_bit()?;
    if q.using_qmatrix {
        q.qm_y = f8(r, 4)?;
        q.qm_u = f8(r, 4)?;
        q.qm_v = if c.separate_uv_delta_q {
            f8(r, 4)?
        } else {
            q.qm_u
        };
    }
    Ok(())
}

/// `read_delta_q( )`.
fn delta_q(r: &mut BitReader<'_>) -> Result<i8, Error> {
    if r.read_bit()? {
        Ok(i8::try_from(su(r, 7)?).unwrap_or(0))
    } else {
        Ok(0)
    }
}

/// `segmentation_params( )` (5.9.14), over the features `load_previous` loaded.
pub(super) fn segmentation(r: &mut BitReader<'_>, h: &mut FrameHeader) -> Result<(), Error> {
    let primary_none = h.primary_ref_frame == PRIMARY_REF_NONE;
    let s = &mut h.segmentation;
    s.segmentation_enabled = r.read_bit()?;
    if !s.segmentation_enabled {
        (s.feature_enabled, s.feature_data) = ([[false; 8]; 8], [[0; 8]; 8]);
    } else if primary_none {
        (s.segmentation_update_map, s.segmentation_update_data) = (true, true);
    } else {
        s.segmentation_update_map = r.read_bit()?;
        s.segmentation_temporal_update = s.segmentation_update_map && r.read_bit()?;
        s.segmentation_update_data = r.read_bit()?;
    }
    if s.segmentation_enabled && s.segmentation_update_data {
        for (enabled, data) in s.feature_enabled.iter_mut().zip(&mut s.feature_data) {
            for (j, (e, d)) in enabled.iter_mut().zip(data.iter_mut()).enumerate() {
                (*e, *d) = (r.read_bit()?, 0);
                if *e {
                    *d = feature(r, j)?;
                }
            }
        }
    }
    (s.seg_id_pre_skip, s.last_active_seg_id) = (false, 0);
    for (i, enabled) in (0u8..).zip(&s.feature_enabled) {
        for (j, &e) in enabled.iter().enumerate() {
            if e {
                s.last_active_seg_id = i;
                s.seg_id_pre_skip |= j >= SEG_LVL_REF_FRAME;
            }
        }
    }
    Ok(())
}

/// One segment feature's `feature_value`, clipped to its range.
fn feature(r: &mut BitReader<'_>, j: usize) -> Result<i16, Error> {
    let bits = FEATURE_BITS.get(j).copied().unwrap_or(0);
    let limit = FEATURE_MAX.get(j).copied().unwrap_or(0);
    if j < SEG_LVL_REF_FRAME {
        let v = su(r, 1 + bits)?;
        Ok(i16::try_from(v).unwrap_or(0).clamp(-limit, limit))
    } else {
        let v = f8(r, bits)?;
        Ok(i16::from(v).clamp(0, limit))
    }
}

/// `delta_q_params( )` and `delta_lf_params( )` (5.9.17 and 5.9.18).
pub(super) fn deltas(r: &mut BitReader<'_>, h: &mut FrameHeader) -> Result<(), Error> {
    h.delta_q_present = h.quantization.base_q_idx > 0 && r.read_bit()?;
    if h.delta_q_present {
        h.delta_q_res = f8(r, 2)?;
        h.delta_lf_present = !h.allow_intrabc && r.read_bit()?;
        if h.delta_lf_present {
            h.delta_lf_res = f8(r, 2)?;
            h.delta_lf_multi = r.read_bit()?;
        }
    }
    Ok(())
}

/// `LosslessArray`, `CodedLossless` and `AllLossless`, from each segment's `get_qindex( 1, … )`.
pub(super) fn lossless(h: &mut FrameHeader) -> Result<(), Error> {
    let q = h.quantization;
    let s = &h.segmentation;
    let no_deltas = [
        q.delta_q_y_dc,
        q.delta_q_u_ac,
        q.delta_q_u_dc,
        q.delta_q_v_ac,
        q.delta_q_v_dc,
    ]
    .iter()
    .all(|&d| d == 0);
    for (i, lossless) in h.lossless_array.iter_mut().enumerate() {
        let alt_q = s.segmentation_enabled
            && s.feature_enabled
                .get(i)
                .and_then(|f| f.first())
                .copied()
                .unwrap_or(false);
        let qindex = if alt_q {
            let data = s.feature_data.get(i).and_then(|d| d.first()).copied();
            (i16::from(q.base_q_idx) + data.unwrap_or(0)).clamp(0, 255)
        } else {
            i16::from(q.base_q_idx)
        };
        *lossless = qindex == 0 && no_deltas;
    }
    h.coded_lossless = h.lossless_array.iter().all(|&l| l);
    h.all_lossless = h.coded_lossless && h.size.frame_width == h.size.upscaled_width;
    if h.coded_lossless && h.delta_q_present {
        return Err(invalid("quantizer deltas in a lossless frame"));
    }
    Ok(())
}

/// `loop_filter_params( )` (5.9.11), over the deltas `load_previous` loaded.
pub(super) fn loop_filter(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    let lf = &mut h.loop_filter;
    if h.coded_lossless || h.allow_intrabc {
        lf.loop_filter_ref_deltas = DEFAULT_REF_DELTAS;
        lf.loop_filter_mode_deltas = [0; 2];
        return Ok(());
    }
    for i in 0..2 {
        if let Some(level) = lf.loop_filter_level.get_mut(i) {
            *level = f8(r, 6)?;
        }
    }
    let [vertical, horizontal, ..] = lf.loop_filter_level;
    if seq.color_config.num_planes() > 1 && (vertical != 0 || horizontal != 0) {
        for i in 2..4 {
            if let Some(level) = lf.loop_filter_level.get_mut(i) {
                *level = f8(r, 6)?;
            }
        }
    }
    lf.loop_filter_sharpness = f8(r, 3)?;
    lf.loop_filter_delta_enabled = r.read_bit()?;
    if lf.loop_filter_delta_enabled {
        lf.loop_filter_delta_update = r.read_bit()?;
        if lf.loop_filter_delta_update {
            updates(r, &mut lf.update_ref_delta, &mut lf.loop_filter_ref_deltas)?;
            updates(
                r,
                &mut lf.update_mode_delta,
                &mut lf.loop_filter_mode_deltas,
            )?;
        }
    }
    Ok(())
}

/// `update_ref_delta` or `update_mode_delta` flags, each followed by its new delta if set.
fn updates(r: &mut BitReader<'_>, flags: &mut [bool], deltas: &mut [i8]) -> Result<(), Error> {
    for (update, delta) in flags.iter_mut().zip(deltas) {
        *update = r.read_bit()?;
        if *update {
            *delta = i8::try_from(su(r, 7)?).unwrap_or(0);
        }
    }
    Ok(())
}

/// `cdef_params( )` (5.9.19).
pub(super) fn cdef(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    if h.coded_lossless || h.allow_intrabc || !seq.enable_cdef {
        return Ok(());
    }
    let c = &mut h.cdef;
    c.cdef_damping_minus_3 = f8(r, 2)?;
    c.cdef_bits = f8(r, 2)?;
    let sec = |r: &mut BitReader<'_>| f8(r, 2).map(|s| if s == 3 { 4 } else { s });
    for i in 0..(1usize << c.cdef_bits) {
        let y = (f8(r, 4)?, sec(r)?);
        let uv = if seq.color_config.num_planes() > 1 {
            (f8(r, 4)?, sec(r)?)
        } else {
            (0, 0)
        };
        for (array, value) in [
            (&mut c.cdef_y_pri_strength, y.0),
            (&mut c.cdef_y_sec_strength, y.1),
            (&mut c.cdef_uv_pri_strength, uv.0),
            (&mut c.cdef_uv_sec_strength, uv.1),
        ] {
            if let Some(v) = array.get_mut(i) {
                *v = value;
            }
        }
    }
    Ok(())
}

/// `lr_params( )` (5.9.20).
pub(super) fn loop_restoration(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    if h.all_lossless || h.allow_intrabc || !seq.enable_restoration {
        return Ok(());
    }
    let c = &seq.color_config;
    let lr = &mut h.loop_restoration;
    let planes = usize::from(c.num_planes());
    for (i, (coded, kind)) in lr
        .lr_type
        .iter_mut()
        .zip(&mut lr.frame_restoration_type)
        .take(planes)
        .enumerate()
    {
        *coded = f8(r, 2)?;
        // Remap_Lr_Type: none, switchable, Wiener, self-guided.
        *kind = [0, 3, 1, 2].get(usize::from(*coded)).copied().unwrap_or(0);
        if *kind != 0 {
            lr.uses_lr = true;
            lr.uses_chroma_lr |= i > 0;
        }
    }
    if lr.uses_lr {
        lr.lr_unit_shift = r.read_bit()?;
        let mut shift = u16::from(lr.lr_unit_shift);
        if seq.use_128x128_superblock {
            shift += 1;
        } else if lr.lr_unit_shift {
            lr.lr_unit_extra_shift = r.read_bit()?;
            shift += u16::from(lr.lr_unit_extra_shift);
        }
        lr.lr_uv_shift = c.subsampling_x && c.subsampling_y && lr.uses_chroma_lr && r.read_bit()?;
        let luma = RESTORATION_TILESIZE_MAX >> (2 - shift.min(2));
        let chroma = luma >> u16::from(lr.lr_uv_shift);
        lr.loop_restoration_size = [luma, chroma, chroma];
    }
    Ok(())
}

/// `read_tx_mode( )`, `frame_reference_mode( )`, `skip_mode_params( )`, `allow_warped_motion`
/// and `reduced_tx_set` (5.9.21 to 5.9.23).
pub(super) fn modes(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    h.tx_mode = if h.coded_lossless {
        0
    } else if r.read_bit()? {
        2
    } else {
        1
    };
    h.reference_select = !h.is_intra() && r.read_bit()?;
    let skip = if h.is_intra() || !h.reference_select || !cx.seq.enable_order_hint {
        None
    } else {
        skip_mode_frames(h, cx)
    };
    if let Some(frames) = skip {
        h.skip_mode_frame = frames;
        h.skip_mode_present = r.read_bit()?;
    }
    h.allow_warped_motion =
        !h.is_intra() && !h.error_resilient_mode && cx.seq.enable_warped_motion && r.read_bit()?;
    h.reduced_tx_set = r.read_bit()?;
    Ok(())
}

/// `SkipModeFrame`, if skip mode is allowed: the nearest forward reference, and the nearest
/// backward one or else the second nearest forward one (5.9.22).
fn skip_mode_frames(h: &FrameHeader, cx: &Context<'_>) -> Option<[u8; 2]> {
    let mut forward: Option<(u8, u8)> = None;
    let mut backward: Option<(u8, u8)> = None;
    for (i, &idx) in (0u8..).zip(&h.ref_frame_idx) {
        let ref_hint = hint(cx, idx);
        let dist = cx.relative_dist(ref_hint, h.order_hint);
        if dist < 0 {
            if forward.is_none_or(|(_, f)| cx.relative_dist(ref_hint, f) > 0) {
                forward = Some((i, ref_hint));
            }
        } else if dist > 0 && backward.is_none_or(|(_, b)| cx.relative_dist(ref_hint, b) < 0) {
            backward = Some((i, ref_hint));
        }
    }
    let (forward_idx, forward_hint) = forward?;
    let other = match backward {
        Some((b, _)) => b,
        None => {
            let mut second: Option<(u8, u8)> = None;
            for (i, &idx) in (0u8..).zip(&h.ref_frame_idx) {
                let ref_hint = hint(cx, idx);
                if cx.relative_dist(ref_hint, forward_hint) < 0
                    && second.is_none_or(|(_, s)| cx.relative_dist(ref_hint, s) > 0)
                {
                    second = Some((i, ref_hint));
                }
            }
            second?.0
        }
    };
    // LAST_FRAME is reference frame 1.
    Some([1 + forward_idx.min(other), 1 + forward_idx.max(other)])
}
