//! An AV1 frame as NVDEC takes it: `CUVIDAV1PICPARAMS` filled from the frame's headers, which
//! `pieria-headers` read, and where each tile lies in its data. Everything a job names is
//! checked against the decoder before any of it reaches the driver.

use pieria_gpu::decode::av1::{Job, SLOTS};
use pieria_headers::av1::FrameType;

use crate::Error;
use crate::ffi::cuvid::{
    Av1GlobalMotion, Av1PicParams, Av1RefFrame, CDEF_BITS, FRAME_BITS, GLOBAL_MOTION_BITS,
    LOOP_FILTER_BITS, NIBBLES, SEGMENTATION_BITS, SEQUENCE_BITS, TILING_BITS, pack, pack_byte,
};

/// `primary_ref_frame` for none (`PRIMARY_REF_NONE`): NVIDIA's driver crashed given 7, which
/// can name a surface (docs/observations/nvdec-av1-decode.md).
const NO_SURFACE: u8 = 0xff;

/// The most tile columns and rows AV1 allows (`MAX_TILE_COLS`, `MAX_TILE_ROWS`).
const MOST_TILES_ACROSS: usize = 64;

/// One frame for NVDEC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) av1: Av1PicParams,
    /// The tiles: their count, and two offsets for each in the job's bitstream.
    pub(crate) slices: u32,
    pub(crate) offsets: Vec<u32>,
    /// `PicWidthInMbs` and `FrameHeightInMbs`.
    pub(crate) macroblocks: [u32; 2],
    pub(crate) reference: bool,
    pub(crate) intra: bool,
}

/// Checks `job` against a decoder of surfaces of `surface` that decodes frames from `smallest`,
/// and gives what NVDEC takes for it; `widths` holds the `FrameWidth` of the frame last decoded
/// into each surface.
pub(crate) fn picture(
    job: &Job,
    surface: [u32; 2],
    smallest: [u32; 2],
    widths: &[u32; SLOTS as usize],
) -> Result<Picture, Error> {
    check(job, surface, smallest)?;
    let h = &job.header;
    let offsets = tile_offsets(job);
    let slices = u32::try_from(job.tiles.len()).map_err(|_| internal())?;
    if !tiles_inside(&offsets, slices, job.bitstream.len()) {
        return Err(internal());
    }
    let width = h.size.upscaled_width;
    Ok(Picture {
        av1: params(job, widths),
        slices,
        offsets,
        macroblocks: [width, h.size.frame_height].map(|s| s.div_ceil(16)),
        reference: h.refresh_frame_flags != 0,
        intra: matches!(h.frame_type, FrameType::Key | FrameType::IntraOnly),
    })
}

/// A header value as a bit field's.
fn b(v: impl Into<u32>) -> u32 {
    v.into()
}

fn internal() -> Error {
    Error::Driver("an AV1 frame outside what its decoder holds")
}

/// Refuses a job naming slots past the decoder's, references it doesn't list, frames outside
/// the surfaces or below the device's smallest, or tiles that don't match the frame's layout or
/// lie outside its bitstream.
fn check(job: &Job, surface: [u32; 2], smallest: [u32; 2]) -> Result<(), Error> {
    let slots: Vec<u8> = job.references.iter().map(|r| r.slot).collect();
    let fits = |[w, h]: [u32; 2]| {
        w <= surface[0] && h <= surface[1] && w >= smallest[0] && h >= smallest[1]
    };
    if job.slot >= SLOTS
        || slots.iter().any(|&s| s >= SLOTS || s == job.slot)
        || job.names.iter().flatten().any(|n| !slots.contains(n))
        || job.pictures.iter().flatten().any(|&s| s >= SLOTS)
        || !fits(job.setup.size)
        || !job.references.iter().all(|r| fits(r.info.size))
    {
        return Err(internal());
    }
    let t = &job.header.tile_info;
    let (cols, rows) = (usize::from(t.tile_cols), usize::from(t.tile_rows));
    let length = job.bitstream.len();
    let inside = |offset: u32, size: u32| {
        offset > 0
            && size > 0
            && usize::try_from(u64::from(offset) + u64::from(size)).is_ok_and(|e| e <= length)
    };
    if !(1..=MOST_TILES_ACROSS).contains(&cols)
        || !(1..=MOST_TILES_ACROSS).contains(&rows)
        || job.tiles.len() != cols * rows
        || t.width_in_sbs_minus_1.len() != cols
        || t.height_in_sbs_minus_1.len() != rows
        || usize::from(t.context_update_tile_id) >= cols * rows
        || u32::try_from(length).is_err()
        || !job.tiles.iter().all(|d| inside(d.offset, d.size))
    {
        return Err(internal());
    }
    Ok(())
}

/// Whether `offsets` are `slices` pairs, each a tile's first byte and the byte after its last,
/// within a bitstream of `length` bytes: what `CUVIDPICPARAMS` hands the driver to read.
pub(crate) fn tiles_inside(offsets: &[u32], slices: u32, length: usize) -> bool {
    let inside = |pair: &[u32]| matches!(pair, [start, end] if start < end && usize::try_from(*end).is_ok_and(|e| e <= length));
    usize::try_from(slices).is_ok_and(|s| offsets.len() == 2 * s) && offsets.chunks(2).all(inside)
}

/// Whether `offsets` are `slices` first bytes of slices, increasing, each inside data of
/// `length` bytes: VC-1's slices as NVDEC takes them.
pub(crate) fn starts_inside(offsets: &[u32], slices: u32, length: usize) -> bool {
    usize::try_from(slices).is_ok_and(|s| s > 0 && offsets.len() == s)
        && offsets.windows(2).all(|w| matches!(w, [a, b] if a < b))
        && offsets
            .iter()
            .all(|&o| usize::try_from(o).is_ok_and(|o| o < length))
}

/// Where each tile lies in the job's bitstream: its first byte, and the byte after its last.
fn tile_offsets(job: &Job) -> Vec<u32> {
    job.tiles
        .iter()
        .flat_map(|t| [t.offset, t.offset.saturating_add(t.size)])
        .collect()
}

/// A loop restoration unit's size as NVDEC takes it: 0, 1, 2 or 3 for 32, 64, 128 or 256
/// samples.
fn restoration_size(samples: u16) -> u8 {
    u8::try_from(samples.clamp(32, 256).ilog2()).unwrap_or(5) - 5
}

/// A CDEF secondary strength as coded: 0 to 3, where the headers' 4 (5.9.19's for a coded 3)
/// is 3 again.
fn coded_sec_strength(strength: u8) -> u8 {
    if strength == 4 { 3 } else { strength }
}

/// `CUVIDAV1PICPARAMS` for `job`, without film grain.
fn params(job: &Job, widths: &[u32; SLOTS as usize]) -> Av1PicParams {
    let (seq, h) = (&*job.sequence, &job.header);
    let c = &seq.color_config;
    let sequence = [
        b(seq.seq_profile),
        b(seq.use_128x128_superblock),
        b(c.subsampling_x),
        b(c.subsampling_y),
        b(c.mono_chrome),
        b(c.bit_depth().saturating_sub(8)),
        b(seq.enable_filter_intra),
        b(seq.enable_intra_edge_filter),
        b(seq.enable_interintra_compound),
        b(seq.enable_masked_compound),
        b(seq.enable_dual_filter),
        b(seq.enable_order_hint),
        b(seq.order_hint_bits_minus_1),
        b(seq.enable_jnt_comp),
        b(seq.enable_superres),
        b(seq.enable_cdef),
        b(seq.enable_restoration),
        // `enable_fgs`: grain is never added, so none is announced.
        0,
    ];
    let frame = [
        b(h.frame_type.code()),
        b(h.show_frame),
        b(h.disable_cdf_update),
        b(h.allow_screen_content_tools),
        b(h.force_integer_mv),
        b(h.size.coded_denom),
        b(h.allow_intrabc),
        b(h.allow_high_precision_mv),
        b(h.interpolation_filter),
        b(h.is_motion_mode_switchable),
        b(h.use_ref_frame_mvs),
        b(h.disable_frame_end_update_cdf),
        b(h.delta_q_present),
        b(h.delta_q_res),
        b(h.quantization.using_qmatrix),
        b(h.coded_lossless),
        b(h.size.use_superres),
        b(h.tx_mode),
        b(h.reference_select),
        b(h.allow_warped_motion),
        b(h.reduced_tx_set),
        b(h.skip_mode_present),
    ];
    let t = &h.tile_info;
    let mut p = Av1PicParams {
        width: h.size.upscaled_width,
        height: h.size.frame_height,
        frame_offset: b(h.order_hint),
        decode_pic_idx: i32::from(job.slot),
        sequence_bits: pack(&sequence, &SEQUENCE_BITS),
        frame_bits: pack(&frame, &FRAME_BITS),
        tiling_bits: pack(
            &[b(t.tile_cols), b(t.tile_rows), b(t.context_update_tile_id)],
            &TILING_BITS,
        ),
        layer_bits: pack_byte(&[b(h.temporal_id), b(h.spatial_id)], &NIBBLES),
        ..Av1PicParams::ZERO
    };
    for (w, &m) in p.tile_widths.iter_mut().zip(&t.width_in_sbs_minus_1) {
        *w = m.saturating_add(1);
    }
    for (w, &m) in p.tile_heights.iter_mut().zip(&t.height_in_sbs_minus_1) {
        *w = m.saturating_add(1);
    }
    quantizer(&mut p, job);
    filters(&mut p, job);
    references(&mut p, job, widths);
    p
}

/// The quantizer and segmentation values.
fn quantizer(p: &mut Av1PicParams, job: &Job) {
    let (q, s) = (&job.header.quantization, &job.header.segmentation);
    p.base_qindex = q.base_q_idx;
    p.qp_y_dc_delta_q = q.delta_q_y_dc;
    p.qp_u_dc_delta_q = q.delta_q_u_dc;
    p.qp_v_dc_delta_q = q.delta_q_v_dc;
    p.qp_u_ac_delta_q = q.delta_q_u_ac;
    p.qp_v_ac_delta_q = q.delta_q_v_ac;
    (p.qm_y, p.qm_u, p.qm_v) = (q.qm_y, q.qm_u, q.qm_v);
    let flags = [
        b(s.segmentation_enabled),
        b(s.segmentation_update_map),
        b(s.segmentation_update_data),
        b(s.segmentation_temporal_update),
    ];
    p.segmentation_bits = pack_byte(&flags, &SEGMENTATION_BITS);
    p.segmentation_feature_data = s.feature_data;
    for (mask, features) in p
        .segmentation_feature_mask
        .iter_mut()
        .zip(&s.feature_enabled)
    {
        *mask = features
            .iter()
            .enumerate()
            .fold(0, |m, (i, &f)| m | (u8::from(f) << i));
    }
}

/// The loop filter, CDEF and loop restoration values, and the skip mode frames. Restoration
/// types are `FrameRestorationType`'s, not `lr_type` as coded, and CDEF's secondary strengths
/// as coded: NVIDIA's driver decoded frames as libdav1d did only so
/// (docs/observations/nvdec-av1-decode.md).
fn filters(p: &mut Av1PicParams, job: &Job) {
    let h = &job.header;
    let (l, c, r) = (&h.loop_filter, &h.cdef, &h.loop_restoration);
    let [y0, y1, u, v] = l.loop_filter_level;
    (
        p.loop_filter_level,
        p.loop_filter_level_u,
        p.loop_filter_level_v,
    ) = ([y0, y1], u, v);
    p.loop_filter_sharpness = l.loop_filter_sharpness;
    p.loop_filter_ref_deltas = l.loop_filter_ref_deltas;
    p.loop_filter_mode_deltas = l.loop_filter_mode_deltas;
    let flags = [
        b(l.loop_filter_delta_enabled),
        b(l.loop_filter_delta_update),
        b(h.delta_lf_present),
        b(h.delta_lf_res),
        b(h.delta_lf_multi),
    ];
    p.loop_filter_bits = pack_byte(&flags, &LOOP_FILTER_BITS);
    p.cdef_bits = pack_byte(&[b(c.cdef_damping_minus_3), b(c.cdef_bits)], &CDEF_BITS);
    let strengths = |pri: &[u8; 8], sec: &[u8; 8]| {
        let mut out = [0; 8];
        for ((o, &p), &s) in out.iter_mut().zip(pri).zip(sec) {
            *o = pack_byte(&[b(p), b(coded_sec_strength(s))], &NIBBLES);
        }
        out
    };
    p.cdef_y_strength = strengths(&c.cdef_y_pri_strength, &c.cdef_y_sec_strength);
    p.cdef_uv_strength = strengths(&c.cdef_uv_pri_strength, &c.cdef_uv_sec_strength);
    p.lr_unit_size = r.loop_restoration_size.map(restoration_size);
    p.lr_type = r.frame_restoration_type;
    if h.skip_mode_present {
        p.skip_mode_frames = pack_byte(&h.skip_mode_frame.map(b), &NIBBLES);
    }
}

/// The reference slots, the references and their global motion. NVIDIA's driver takes the
/// surface (the GPU path's slot) of every one of AV1's eight reference slots in
/// `ref_frame_map`; a surface, not an index into that map, in each reference's `index` and in
/// `primary_ref_frame`; and each reference's `FrameWidth`, before superres upscaling, as its
/// width (docs/observations/nvdec-av1-decode.md).
fn references(p: &mut Av1PicParams, job: &Job, widths: &[u32; SLOTS as usize]) {
    let h = &job.header;
    p.ref_frame_map = job.pictures.map(|s| s.unwrap_or(job.slot));
    p.primary_ref_frame = NO_SURFACE;
    let Some(names) = job.names else {
        return;
    };
    if let Some(&slot) = names.get(usize::from(h.primary_ref_frame)) {
        p.primary_ref_frame = slot;
    }
    let gm = &h.global_motion;
    for (i, &slot) in names.iter().enumerate() {
        let height = job
            .references
            .iter()
            .find(|r| r.slot == slot)
            .map_or(0, |r| r.info.size[1]);
        let width = widths.get(usize::from(slot)).copied().unwrap_or(0);
        if let Some(r) = p.ref_frame.get_mut(i) {
            *r = Av1RefFrame {
                width,
                height,
                index: slot,
                reserved: [0; 3],
            };
        }
        if let (Some(g), Some(&kind), Some(&wmmat)) = (
            p.global_motion.get_mut(i),
            gm.gm_type.get(i + 1),
            gm.gm_params.get(i + 1),
        ) {
            let bits = pack_byte(&[0, b(kind)], &GLOBAL_MOTION_BITS);
            *g = Av1GlobalMotion {
                bits,
                reserved: [0; 3],
                wmmat,
            };
        }
    }
}

#[cfg(test)]
mod tests;
