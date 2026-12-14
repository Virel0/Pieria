//! OBUs (5.3): the temporal delimiter, the sequence header (5.5) and a frame OBU (5.10) holding
//! a frame's uncompressed header (5.9) and its one tile group (5.11.1).
//!
//! The sequence header turns off every tool the encoder doesn't use: 64 × 64 superblocks, no
//! filter intra or intra edge filter, no compound, warped or dual-filter tools and no order
//! hints (so no motion field from earlier frames and no skip mode), no screen content tools, no
//! superres, no film grain; CDEF and loop restoration only when they are among the tools
//! asked for. Each frame is shown: a key frame, or an
//! inter frame predicting from the frame before, which every reference slot names and only
//! slot 0 is refreshed with. Every frame starts from the default CDFs and doesn't save its
//! own, and has one tile, the loop filter levels chosen for it without deltas, no
//! segmentation, quantizer deltas or quantizer matrices, and `TX_MODE_LARGEST`; inter frames use the regular eight-tap filter,
//! single references, no global motion and no motion modes.

use crate::bits::{BitWriter, leb128};
use crate::frame::ALLOW_HIGH_PRECISION_MV;
use crate::tools::{Filters, Tools};

/// OBU types (6.2.2).
pub(crate) mod kind {
    /// `OBU_SEQUENCE_HEADER`.
    pub(crate) const SEQUENCE_HEADER: u8 = 1;
    /// `OBU_TEMPORAL_DELIMITER`.
    pub(crate) const TEMPORAL_DELIMITER: u8 = 2;
    /// `OBU_FRAME`.
    pub(crate) const FRAME: u8 = 6;
}

/// `seq_level_idx` 31, the maximum parameters level: no level's limits are claimed.
const LEVEL_UNCONSTRAINED: u32 = 31;

/// Annex A's levels whose picture size limits differ from the level before, smallest first:
/// `seq_level_idx` (2.0, 2.1, 3.0, 3.1, 4.0, 5.0, 6.0), `MaxPicSize`, `MaxHSize`, `MaxVSize`.
/// The levels between share these limits and differ only in rates.
const LEVELS: [(u32, u32, u32, u32); 7] = [
    (0, 147_456, 2048, 1152),
    (1, 278_784, 2816, 1584),
    (4, 665_856, 4352, 2448),
    (5, 1_065_024, 5504, 3096),
    (8, 2_359_296, 6144, 3456),
    (12, 8_912_896, 8192, 4352),
    (16, 35_651_584, 16384, 8704),
];
/// `MAX_TILE_WIDTH` (3).
const MAX_TILE_WIDTH: u32 = 4096;
/// `MAX_TILE_AREA` (3).
const MAX_TILE_AREA: u32 = 4096 * 2304;

/// What the headers say about the stream.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stream {
    /// The frame's size in luma samples.
    pub(crate) width: u32,
    /// See `width`.
    pub(crate) height: u32,
    /// 8 or 10.
    pub(crate) bit_depth: u8,
}

/// An OBU with its size field (5.3.1): the header byte, `leb128(obu_size)`, the payload.
pub(crate) fn obu(kind: u8, payload: &[u8], out: &mut Vec<u8>) {
    // obu_forbidden_bit 0, obu_type, obu_extension_flag 0, obu_has_size_field 1, reserved 0.
    out.push((kind << 3) | 0b010);
    leb128(payload.len() as u64, out);
    out.extend_from_slice(payload);
}

/// The payload of a sequence header OBU (5.5) for `stream`, enabling the in-loop filters of
/// `tools` that need it.
pub(crate) fn sequence_header(stream: &Stream, tools: Tools) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.f(3, 0); // seq_profile: Main, 8 or 10 bits 4:2:0.
    w.flag(false); // still_picture
    w.flag(false); // reduced_still_picture_header
    w.flag(false); // timing_info_present_flag
    w.flag(false); // initial_display_delay_present_flag
    w.f(5, 0); // operating_points_cnt_minus_1
    w.f(12, 0); // operating_point_idc[ 0 ]
    let level = level(stream.width, stream.height);
    w.f(5, level); // seq_level_idx[ 0 ]
    if level > 7 {
        w.flag(false); // seq_tier[ 0 ]: Main
    }
    let width_bits = bits_for(stream.width - 1);
    let height_bits = bits_for(stream.height - 1);
    w.f(4, width_bits - 1);
    w.f(4, height_bits - 1);
    w.f(width_bits, stream.width - 1);
    w.f(height_bits, stream.height - 1);
    w.flag(false); // frame_id_numbers_present_flag
    w.flag(false); // use_128x128_superblock
    w.flag(false); // enable_filter_intra
    w.flag(false); // enable_intra_edge_filter
    w.flag(false); // enable_interintra_compound
    w.flag(false); // enable_masked_compound
    w.flag(false); // enable_warped_motion
    w.flag(false); // enable_dual_filter
    w.flag(false); // enable_order_hint
    w.flag(false); // seq_choose_screen_content_tools
    w.flag(false); // seq_force_screen_content_tools
    w.flag(false); // enable_superres
    w.flag(tools.cdef); // enable_cdef
    w.flag(tools.restoration); // enable_restoration
    // color_config( ) (5.5.2).
    w.flag(stream.bit_depth > 8); // high_bitdepth
    w.flag(false); // mono_chrome
    w.flag(false); // color_description_present_flag
    w.flag(false); // color_range: studio swing
    w.f(2, 0); // chroma_sample_position: CSP_UNKNOWN
    w.flag(false); // separate_uv_delta_q
    w.flag(false); // film_grain_params_present
    w.trailing_bits();
    w.into_bytes()
}

/// The `seq_level_idx` claimed for frames of `width` × `height`: the smallest level of annex A
/// whose `MaxPicSize`, `MaxHSize` and `MaxVSize` hold them, or 31 (maximum parameters) where
/// none does or a side is under 16, the smallest annex A allows. The limits on rates, tiles
/// per second and compression depend on the frame rate and sizes, which the encoder doesn't
/// know, so they are the host's to keep.
pub(crate) fn level(width: u32, height: u32) -> u32 {
    if width < 16 || height < 16 {
        return LEVEL_UNCONSTRAINED;
    }
    let size = u64::from(width) * u64::from(height);
    LEVELS
        .iter()
        .find(|&&(_, pic, h, v)| size <= u64::from(pic) && width <= h && height <= v)
        .map_or(LEVEL_UNCONSTRAINED, |&(idx, ..)| idx)
}

/// The most bytes a frame's OBU of `width` × `height` may take: Annex A requires every level
/// but 31 to keep `CompressedRatio` at 0.8 or more at any frame rate, where `CompressedSize` is
/// the frame's OBU bytes less 128 and `UnCompressedSize` is `(width × height × 15) >> 3` in the
/// Main profile. The encoder holds frames claiming level 31 to the same bound, which keeps its
/// buffers to it.
pub(crate) fn max_frame_bytes(width: u32, height: u32) -> u64 {
    let uncompressed = (u64::from(width) * u64::from(height) * 15) >> 3;
    128 + uncompressed * 5 / 4
}

/// Bits needed for `value`, at least 1.
fn bits_for(value: u32) -> u32 {
    (32 - value.leading_zeros()).max(1)
}

/// `tile_log2( blkSize, target )` (5.9.16).
fn tile_log2(block: u32, target: u32) -> u32 {
    let mut k = 0;
    while (u64::from(block) << k) < u64::from(target) {
        k += 1;
    }
    k
}

/// What `tile_info( )` (5.9.15) derives from a frame's size before reading anything.
struct TileLimits {
    min_log2_tile_cols: u32,
    max_log2_tile_cols: u32,
    max_log2_tile_rows: u32,
    min_log2_tiles: u32,
}

/// [`TileLimits`] for a frame of `width` × `height` with 64 × 64 superblocks.
fn tile_limits(width: u32, height: u32) -> TileLimits {
    let mi_cols = 2 * width.div_ceil(8);
    let mi_rows = 2 * height.div_ceil(8);
    let sb_cols = (mi_cols + 15) >> 4;
    let sb_rows = (mi_rows + 15) >> 4;
    let max_tile_width_sb = MAX_TILE_WIDTH >> 6;
    let max_tile_area_sb = MAX_TILE_AREA >> 12;
    let min_log2_tile_cols = tile_log2(max_tile_width_sb, sb_cols);
    TileLimits {
        min_log2_tile_cols,
        max_log2_tile_cols: tile_log2(1, sb_cols.min(64)),
        max_log2_tile_rows: tile_log2(1, sb_rows.min(64)),
        min_log2_tiles: min_log2_tile_cols
            .max(tile_log2(max_tile_area_sb, sb_rows.saturating_mul(sb_cols))),
    }
}

/// Whether one tile can hold a frame of `width` × `height`: 5.9.15 allows a tile at most 64
/// superblocks wide and 2304 superblocks in all, counted in whole 64 × 64 superblocks, so
/// that `minLog2Tiles` is 0.
pub(crate) fn fits_one_tile(width: u32, height: u32) -> bool {
    tile_limits(width, height).min_log2_tiles == 0
}

/// The payload of a frame OBU: a shown key frame's uncompressed header at `base_q_idx` with
/// the in-loop filters of `filters`, then its tile group of the one tile `tile`.
pub(crate) fn frame(stream: &Stream, base_q_idx: u8, filters: &Filters, tile: &[u8]) -> Vec<u8> {
    uncompressed(stream, base_q_idx, false, filters, tile)
}

/// The payload of a frame OBU of a shown inter frame at `base_q_idx` with `filters`, then its
/// tile.
pub(crate) fn inter_frame(
    stream: &Stream,
    base_q_idx: u8,
    filters: &Filters,
    tile: &[u8],
) -> Vec<u8> {
    uncompressed(stream, base_q_idx, true, filters, tile)
}

/// `PRIMARY_REF_NONE`: the frame loads nothing from a reference frame.
const PRIMARY_REF_NONE: u32 = 7;
/// `REFS_PER_FRAME`.
const REFS_PER_FRAME: usize = 7;

/// A frame OBU's payload: a key frame's header, or an inter frame's if `inter`, then the tile.
fn uncompressed(
    stream: &Stream,
    base_q_idx: u8,
    inter: bool,
    filters: &Filters,
    tile: &[u8],
) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.flag(false); // show_existing_frame
    w.f(2, u32::from(inter)); // frame_type: KEY_FRAME or INTER_FRAME
    w.flag(true); // show_frame
    if inter {
        w.flag(false); // error_resilient_mode
    }
    w.flag(false); // disable_cdf_update
    w.flag(false); // frame_size_override_flag
    // order_hint takes no bits without order hints.
    if inter {
        w.f(3, PRIMARY_REF_NONE); // primary_ref_frame
        w.f(8, 1); // refresh_frame_flags: slot 0, which every reference names.
        for _ in 0..REFS_PER_FRAME {
            w.f(3, 0); // ref_frame_idx[ i ]
        }
    }
    // frame_size( ) takes no bits without an override or superres.
    w.flag(false); // render_and_frame_size_different
    if inter {
        w.flag(ALLOW_HIGH_PRECISION_MV); // allow_high_precision_mv
        w.flag(false); // is_filter_switchable
        w.f(2, 0); // interpolation_filter: EIGHTTAP
        w.flag(false); // is_motion_mode_switchable
        // use_ref_frame_mvs isn't coded without enable_ref_frame_mvs.
    }
    w.flag(true); // disable_frame_end_update_cdf
    tile_info(stream, &mut w);
    // quantization_params( ) (5.9.12).
    w.f(8, u32::from(base_q_idx));
    w.flag(false); // DeltaQYDc: delta_coded
    w.flag(false); // DeltaQUDc: delta_coded
    w.flag(false); // DeltaQUAc: delta_coded
    w.flag(false); // using_qmatrix
    w.flag(false); // segmentation_enabled
    if base_q_idx > 0 {
        w.flag(false); // delta_q_present
    }
    loop_filter_params(filters, &mut w);
    if let Some((cdef, _)) = &filters.cdef {
        cdef_params(cdef, &mut w);
    }
    if let Some(lr) = &filters.lr {
        lr_params(lr, &mut w);
    }
    w.flag(false); // tx_mode_select: TX_MODE_LARGEST
    if inter {
        w.flag(false); // reference_select
        // skip_mode_present isn't coded without reference_select, nor allow_warped_motion
        // without enable_warped_motion.
    }
    w.flag(false); // reduced_tx_set
    if inter {
        for _ in 0..REFS_PER_FRAME {
            w.flag(false); // is_global: IDENTITY
        }
    }
    // frame_obu( ): byte_alignment( ), then the tile group, whose one tile needs no header.
    w.byte_alignment();
    let mut out = w.into_bytes();
    out.extend_from_slice(tile);
    out
}

/// `loop_filter_params( )` (5.9.11): the levels, the chroma ones only after a luma level that
/// isn't 0, the sharpness, and no deltas.
fn loop_filter_params(filters: &Filters, w: &mut BitWriter) {
    let [y_v, y_h, u, v] = filters.lf.level.map(u32::from);
    w.f(6, y_v);
    w.f(6, y_h);
    if y_v != 0 || y_h != 0 {
        w.f(6, u);
        w.f(6, v);
    }
    w.f(3, u32::from(filters.lf.sharpness));
    w.flag(false); // loop_filter_delta_enabled
}

/// `cdef_params( )` (5.9.19) of a sequence that enables CDEF: the damping, `cdef_bits`, and
/// each set's strengths, a secondary strength of 4 coded as 3.
fn cdef_params(cdef: &crate::cdef::Cdef, w: &mut BitWriter) {
    w.f(2, u32::from(cdef.damping.saturating_sub(3))); // cdef_damping_minus_3
    w.f(2, u32::from(cdef.bits));
    let code = |sec: u8| u32::from(if sec == 4 { 3 } else { sec });
    for (y, uv) in cdef.y.iter().zip(&cdef.uv).take(1 << cdef.bits) {
        w.f(4, u32::from(y.0));
        w.f(2, code(y.1));
        w.f(4, u32::from(uv.0));
        w.f(2, code(uv.1));
    }
}

/// `lr_params( )` (5.9.20) of a sequence that enables loop restoration, with 64 × 64
/// superblocks and 4:2:0: each plane's `lr_type`, then the unit sizes if a plane uses it.
fn lr_params(lr: &crate::restore::Restoration, w: &mut BitWriter) {
    use crate::restore::kind;
    for &k in &lr.kind {
        // The inverse of Remap_Lr_Type.
        w.f(
            2,
            match k {
                kind::SWITCHABLE => 1,
                kind::WIENER => 2,
                kind::SGRPROJ => 3,
                _ => 0,
            },
        );
    }
    if lr.uses_lr() {
        w.flag(lr.unit_shift > 0); // lr_unit_shift
        if lr.unit_shift > 0 {
            w.flag(lr.unit_shift > 1); // lr_unit_extra_shift
        }
        if lr.kind.iter().skip(1).any(|&k| k != kind::NONE) {
            w.flag(lr.uv_shift > 0); // lr_uv_shift
        }
    }
}

/// `tile_info( )` (5.9.15) for one tile with uniform spacing: no increments.
fn tile_info(stream: &Stream, w: &mut BitWriter) {
    let TileLimits {
        min_log2_tile_cols,
        max_log2_tile_cols,
        max_log2_tile_rows,
        min_log2_tiles,
    } = tile_limits(stream.width, stream.height);
    w.flag(true); // uniform_tile_spacing_flag
    if min_log2_tile_cols < max_log2_tile_cols {
        w.flag(false); // increment_tile_cols_log2
    }
    let min_log2_tile_rows = min_log2_tiles.saturating_sub(min_log2_tile_cols);
    if min_log2_tile_rows < max_log2_tile_rows {
        w.flag(false); // increment_tile_rows_log2
    }
}

#[cfg(test)]
mod tests;
