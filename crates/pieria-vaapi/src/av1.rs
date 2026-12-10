//! AV1's VA-API buffers for one frame, built from the front end's [`Job`] as plain values: the
//! picture parameters and each tile's parameters. Nothing here calls libva, so all of it is
//! tested and fuzzed without a GPU; every surface, tile and offset is checked here against the
//! job before it can reach a driver. Film grain is left out, as the Vulkan path leaves it
//! (`docs/decisions/gpu-av1-decode.md`).

use pieria_gpu::decode::av1::Job;
use pieria_headers::av1::{
    Cdef, FrameHeader, GlobalMotion, LoopFilter, LoopRestoration, Quantization, SequenceHeader,
};

use crate::error::{DecodeError, unsupported};
use crate::ffi::av1::{
    FilmGrain, PictureParameterBuffer, Segmentation, SliceParameterBuffer, WarpedMotion,
};
use crate::ffi::{INVALID_ID, SLICE_DATA_FLAG_ALL};

/// The most tile columns, and the most tile rows, VA-API's arrays describe: each holds 63
/// sizes, the last column's or row's following from the frame's. AV1 allows as many.
const MOST_TILE_SPANS: usize = 64;

/// The buffers that decode one AV1 frame.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    pub(crate) tiles: Vec<SliceParameterBuffer>,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]`. Unsupported past 64 tile
/// columns or rows; refused where the job names a slot without a surface or a tile lies outside
/// its data.
pub(crate) fn buffers(job: &Job, surfaces: &[u32]) -> Result<Buffers, DecodeError> {
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    let h = &job.header;
    let t = &h.tile_info;
    let (cols, rows) = (usize::from(t.tile_cols), usize::from(t.tile_rows));
    if cols > MOST_TILE_SPANS || rows > MOST_TILE_SPANS {
        return Err(unsupported(format!(
            "AV1 frames of {cols}x{rows} tiles (VA-API describes up to 64 columns and 64 rows)"
        )));
    }
    if cols == 0 || job.tiles.len() != cols * rows {
        return Err(DecodeError::Internal("a frame's tiles out of shape"));
    }
    // Each reference slot a frame names holds its frame's surface; the slots it doesn't name
    // hold the first it does (an intra frame names none and has every slot empty).
    let mut ref_frame_map = [INVALID_ID; 8];
    if let Some(names) = job.names {
        let first = surface(names[0])?;
        ref_frame_map = [first; 8];
        for (&idx, &slot) in h.ref_frame_idx.iter().zip(&names) {
            if let Some(entry) = ref_frame_map.get_mut(usize::from(idx)) {
                *entry = surface(slot)?;
            }
        }
    }
    let target = surface(job.slot)?;
    let length = u64::try_from(job.bitstream.len()).unwrap_or(u64::MAX);
    let mut tiles = Vec::with_capacity(job.tiles.len());
    for (i, tile) in job.tiles.iter().enumerate() {
        if tile.size == 0 || u64::from(tile.offset) + u64::from(tile.size) > length {
            return Err(DecodeError::Internal("a tile outside its frame's data"));
        }
        tiles.push(SliceParameterBuffer {
            slice_data_size: tile.size,
            slice_data_offset: tile.offset,
            slice_data_flag: SLICE_DATA_FLAG_ALL,
            tile_row: u16::try_from(i / cols).unwrap_or(0),
            tile_column: u16::try_from(i % cols).unwrap_or(0),
            tg_start: 0,
            tg_end: 0,
            anchor_frame_idx: 0,
            tile_idx_in_tile_list: 0,
            va_reserved: [0; 4],
        });
    }
    let picture = picture_parameters(&job.sequence, h, target, ref_frame_map);
    Ok(Buffers { picture, tiles })
}

fn picture_parameters(
    seq: &SequenceHeader,
    h: &FrameHeader,
    target: u32,
    ref_frame_map: [u32; 8],
) -> PictureParameterBuffer {
    let t = &h.tile_info;
    let mut widths = [0u16; 63];
    let mut heights = [0u16; 63];
    widths
        .iter_mut()
        .zip(&t.width_in_sbs_minus_1)
        .for_each(|(w, v)| *w = *v);
    heights
        .iter_mut()
        .zip(&t.height_in_sbs_minus_1)
        .for_each(|(w, v)| *w = *v);
    let narrow = |v: u32| u16::try_from(v.saturating_sub(1)).unwrap_or(u16::MAX);
    let (quantization, filters) = (&h.quantization, &h.loop_filter);
    PictureParameterBuffer {
        profile: seq.seq_profile,
        order_hint_bits_minus_1: seq.order_hint_bits_minus_1,
        bit_depth_idx: match seq.color_config.bit_depth() {
            10 => 1,
            12 => 2,
            _ => 0,
        },
        matrix_coefficients: seq.color_config.matrix_coefficients,
        seq_info_fields: sequence_fields(seq),
        current_frame: target,
        current_display_picture: target,
        anchor_frames_num: 0,
        anchor_frames_list: 0,
        frame_width_minus1: narrow(h.size.upscaled_width),
        frame_height_minus1: narrow(h.size.frame_height),
        output_frame_width_in_tiles_minus_1: 0,
        output_frame_height_in_tiles_minus_1: 0,
        ref_frame_map,
        ref_frame_idx: h.ref_frame_idx,
        primary_ref_frame: h.primary_ref_frame,
        order_hint: h.order_hint,
        seg_info: segmentation(h),
        film_grain_info: FilmGrain::NONE,
        tile_cols: u8::try_from(t.tile_cols).unwrap_or(u8::MAX),
        tile_rows: u8::try_from(t.tile_rows).unwrap_or(u8::MAX),
        width_in_sbs_minus_1: widths,
        height_in_sbs_minus_1: heights,
        tile_count_minus_1: 0,
        context_update_tile_id: t.context_update_tile_id,
        pic_info_fields: picture_fields(h),
        superres_scale_denominator: if h.size.use_superres {
            h.size.superres_denom
        } else {
            8
        },
        interp_filter: h.interpolation_filter,
        filter_level: [filters.loop_filter_level[0], filters.loop_filter_level[1]],
        filter_level_u: filters.loop_filter_level[2],
        filter_level_v: filters.loop_filter_level[3],
        loop_filter_info_fields: loop_filter_fields(filters),
        ref_deltas: filters.loop_filter_ref_deltas,
        mode_deltas: filters.loop_filter_mode_deltas,
        base_qindex: quantization.base_q_idx,
        y_dc_delta_q: quantization.delta_q_y_dc,
        u_dc_delta_q: quantization.delta_q_u_dc,
        u_ac_delta_q: quantization.delta_q_u_ac,
        v_dc_delta_q: quantization.delta_q_v_dc,
        v_ac_delta_q: quantization.delta_q_v_ac,
        qmatrix_fields: qmatrix_fields(quantization),
        mode_control_fields: mode_control_fields(h),
        cdef_damping_minus_3: h.cdef.cdef_damping_minus_3,
        cdef_bits: h.cdef.cdef_bits,
        cdef_y_strengths: strengths(&h.cdef, true),
        cdef_uv_strengths: strengths(&h.cdef, false),
        loop_restoration_fields: restoration_fields(&h.loop_restoration),
        wm: warped_motion(&h.global_motion),
        va_reserved: [0; 8],
    }
}

fn sequence_fields(seq: &SequenceHeader) -> u32 {
    let c = &seq.color_config;
    let bit = |on: bool, at: u32| u32::from(on) << at;
    bit(seq.still_picture, 0)
        | bit(seq.use_128x128_superblock, 1)
        | bit(seq.enable_filter_intra, 2)
        | bit(seq.enable_intra_edge_filter, 3)
        | bit(seq.enable_interintra_compound, 4)
        | bit(seq.enable_masked_compound, 5)
        | bit(seq.enable_dual_filter, 6)
        | bit(seq.enable_order_hint, 7)
        | bit(seq.enable_jnt_comp, 8)
        | bit(seq.enable_cdef, 9)
        | bit(c.mono_chrome, 10)
        | bit(c.color_range, 11)
        | bit(c.subsampling_x, 12)
        | bit(c.subsampling_y, 13)
        | bit(seq.film_grain_params_present, 15)
}

fn picture_fields(h: &FrameHeader) -> u32 {
    let bit = |on: bool, at: u32| u32::from(on) << at;
    u32::from(h.frame_type.code() & 3)
        | bit(h.show_frame, 2)
        | bit(h.showable_frame, 3)
        | bit(h.error_resilient_mode, 4)
        | bit(h.disable_cdf_update, 5)
        | bit(h.allow_screen_content_tools, 6)
        | bit(h.force_integer_mv, 7)
        | bit(h.allow_intrabc, 8)
        | bit(h.size.use_superres, 9)
        | bit(h.allow_high_precision_mv, 10)
        | bit(h.is_motion_mode_switchable, 11)
        | bit(h.use_ref_frame_mvs, 12)
        | bit(h.disable_frame_end_update_cdf, 13)
        | bit(h.tile_info.uniform_tile_spacing_flag, 14)
        | bit(h.allow_warped_motion, 15)
}

fn segmentation(h: &FrameHeader) -> Segmentation {
    let s = &h.segmentation;
    let bit = |on: bool, at: u32| u32::from(on) << at;
    Segmentation {
        segment_info_fields: bit(s.segmentation_enabled, 0)
            | bit(s.segmentation_update_map, 1)
            | bit(s.segmentation_temporal_update, 2)
            | bit(s.segmentation_update_data, 3),
        feature_data: s.feature_data,
        feature_mask: s.feature_enabled.map(|features| {
            features
                .iter()
                .enumerate()
                .fold(0, |m, (i, &on)| m | (u8::from(on) << i))
        }),
        va_reserved: [0; 4],
    }
}

fn loop_filter_fields(l: &LoopFilter) -> u8 {
    (l.loop_filter_sharpness & 7)
        | u8::from(l.loop_filter_delta_enabled) << 3
        | u8::from(l.loop_filter_delta_update) << 4
}

fn qmatrix_fields(q: &Quantization) -> u16 {
    u16::from(q.using_qmatrix)
        | u16::from(q.qm_y & 0xf) << 1
        | u16::from(q.qm_u & 0xf) << 5
        | u16::from(q.qm_v & 0xf) << 9
}

fn mode_control_fields(h: &FrameHeader) -> u32 {
    let bit = |on: bool, at: u32| u32::from(on) << at;
    bit(h.delta_q_present, 0)
        | u32::from(h.delta_q_res & 3) << 1
        | bit(h.delta_lf_present, 3)
        | u32::from(h.delta_lf_res & 3) << 4
        | bit(h.delta_lf_multi, 6)
        | u32::from(h.tx_mode & 3) << 7
        | bit(h.reference_select, 9)
        | bit(h.reduced_tx_set, 10)
        | bit(h.skip_mode_present, 11)
}

/// CDEF's strengths as VA-API packs them: the primary strength over the coded secondary
/// strength (0 to 3, where 3 stands for 4) in the low two bits.
fn strengths(c: &Cdef, luma: bool) -> [u8; 8] {
    let (primary, secondary) = if luma {
        (c.cdef_y_pri_strength, c.cdef_y_sec_strength)
    } else {
        (c.cdef_uv_pri_strength, c.cdef_uv_sec_strength)
    };
    let mut out = [0; 8];
    for ((o, p), s) in out.iter_mut().zip(primary).zip(secondary) {
        let coded = if s == 4 { 3 } else { s & 3 };
        *o = (p & 0xf) << 2 | coded;
    }
    out
}

/// Each plane's `FrameRestorationType`, and the restoration unit sizes as shifts: luma's from
/// 64 samples, chroma's from luma's.
fn restoration_fields(l: &LoopRestoration) -> u16 {
    let log2 = |size: u16| size.max(1).ilog2();
    let [y, u, v] = l.frame_restoration_type.map(|t| u16::from(t & 3));
    let unit_shift = log2(l.loop_restoration_size[0]).saturating_sub(6);
    let uv_shift = log2(l.loop_restoration_size[0]) > log2(l.loop_restoration_size[1]);
    let unit_shift = u16::try_from(unit_shift.min(3)).unwrap_or(0);
    y | u << 2 | v << 4 | unit_shift << 6 | u16::from(uv_shift) << 8
}

/// The global motion of `LAST_FRAME` to `ALTREF_FRAME`, each as its type and six parameters.
fn warped_motion(g: &GlobalMotion) -> [WarpedMotion; 7] {
    let mut wm = [WarpedMotion {
        wmtype: 0,
        wmmat: [0; 8],
        invalid: 0,
        va_reserved: [0; 4],
    }; 7];
    for (i, w) in wm.iter_mut().enumerate() {
        let reference = i + 1;
        w.wmtype = g.gm_type.get(reference).copied().map_or(0, i32::from);
        if let Some(params) = g.gm_params.get(reference) {
            w.wmmat.iter_mut().zip(params).for_each(|(m, p)| *m = *p);
        }
    }
    wm
}

impl crate::decoder::FrontEnd for pieria_gpu::decode::av1::Stream {
    type Job = Job;

    fn new(limits: &pieria_core::Limits) -> Self {
        Self::new(limits)
    }

    fn push(
        &mut self,
        unit: &[u8],
        steps: &mut Vec<pieria_gpu::decode::av1::Av1Step>,
    ) -> Result<(), DecodeError> {
        Self::push(self, unit, steps).map_err(DecodeError::from)
    }

    /// Nothing waits at the end: each frame shown is read out as it comes.
    fn finish(&mut self, _: &mut Vec<pieria_gpu::decode::av1::Av1Step>) {}

    fn stats(&self) -> pieria_gpu::decode::Stats {
        Self::stats(self)
    }
}

impl crate::decoder::Picture for Job {
    fn format(&self) -> &pieria_gpu::decode::Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    /// Main profile streams, 8-bit and 10-bit alike, decode with VA-API's profile 0.
    fn profiles(_: &pieria_gpu::decode::Format) -> Result<&'static [i32], DecodeError> {
        Ok(&[crate::ffi::profile::AV1_PROFILE_0])
    }

    fn submit(
        &self,
        session: &mut crate::sys::Session,
        _: &[bool],
    ) -> Result<crate::decoder::Submitted, DecodeError> {
        let b = buffers(self, session.surfaces())?;
        let slot = usize::from(self.slot);
        let none: Option<&PictureParameterBuffer> = None;
        session.decode(slot, &b.picture, none, &b.tiles, &self.bitstream)?;
        Ok(crate::decoder::Submitted::Decoded)
    }
}

#[cfg(test)]
mod tests;
