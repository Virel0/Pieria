//! The parts of a picture parameter set with structure of their own: tiles, deblocking control
//! and the range extension.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::Pps;
use crate::hevc::sps::{Ranges, Sps};
use crate::invalid;

/// How a picture is cut into tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tiles {
    /// `num_tile_columns_minus1`, 0 to 19.
    pub num_tile_columns_minus1: u8,
    /// `num_tile_rows_minus1`, 0 to 21.
    pub num_tile_rows_minus1: u8,
    /// `uniform_spacing_flag`.
    pub uniform_spacing: bool,
    /// `column_width_minus1[ i ]`, in coding tree blocks, for every column but the last, if
    /// the spacing isn't uniform.
    pub column_width_minus1: Vec<u16>,
    /// `row_height_minus1[ i ]`, likewise for rows.
    pub row_height_minus1: Vec<u16>,
    /// `loop_filter_across_tiles_enabled_flag`.
    pub loop_filter_across_tiles_enabled: bool,
}

impl Tiles {
    /// `colWidth[ i ]` (6-3 and 6-4): each column's width in coding tree blocks.
    pub fn column_widths(&self, sps: &Sps) -> Vec<u32> {
        spans(
            sps.pic_width_in_ctbs(),
            self.num_tile_columns_minus1,
            self.uniform_spacing,
            &self.column_width_minus1,
        )
    }

    /// `rowHeight[ j ]` (6-5 and 6-6): each row's height in coding tree blocks.
    pub fn row_heights(&self, sps: &Sps) -> Vec<u32> {
        spans(
            sps.pic_height_in_ctbs(),
            self.num_tile_rows_minus1,
            self.uniform_spacing,
            &self.row_height_minus1,
        )
    }
}

/// The spans of `minus1` + 1 tiles over `total` blocks: even, or as given with the rest last.
fn spans(total: u32, minus1: u8, uniform: bool, given: &[u16]) -> Vec<u32> {
    let count = u32::from(minus1) + 1;
    if uniform {
        let (total, count) = (u64::from(total), u64::from(count));
        return (0..count)
            .map(|i| ((i + 1) * total) / count - (i * total) / count)
            .map(|span| u32::try_from(span).unwrap_or(u32::MAX))
            .collect();
    }
    let mut out: Vec<u32> = given.iter().map(|&w| u32::from(w) + 1).collect();
    let used: u32 = out.iter().sum();
    out.push(total.saturating_sub(used));
    out
}

/// Reads the tile fields: at most 20 columns and 22 rows, none wider or taller than the
/// picture, and with explicit spacing, every tile at least one block across.
pub(super) fn tiles(r: &mut BitReader<'_>, sps: &Sps) -> Result<Tiles, Error> {
    let (width, height) = (sps.pic_width_in_ctbs(), sps.pic_height_in_ctbs());
    let columns = r.read_ue()?;
    let rows = r.read_ue()?;
    let fits = |n: u64, blocks: u32, most: u64| n < u64::from(blocks) && n < most;
    if !fits(columns, width, 20) || !fits(rows, height, 22) || columns + rows == 0 {
        return Err(invalid("tiles that don't fit the picture"));
    }
    let mut t = Tiles {
        num_tile_columns_minus1: u8::try_from(columns).unwrap_or(0),
        num_tile_rows_minus1: u8::try_from(rows).unwrap_or(0),
        uniform_spacing: r.read_bit()?,
        column_width_minus1: Vec::new(),
        row_height_minus1: Vec::new(),
        loop_filter_across_tiles_enabled: true,
    };
    if !t.uniform_spacing {
        t.column_width_minus1 = explicit(r, columns, width)?;
        t.row_height_minus1 = explicit(r, rows, height)?;
    }
    t.loop_filter_across_tiles_enabled = r.read_bit()?;
    Ok(t)
}

/// `count` spans given explicitly, which must leave at least one block of `total` for the last.
fn explicit(r: &mut BitReader<'_>, count: u64, total: u32) -> Result<Vec<u16>, Error> {
    let mut out = Vec::new();
    let mut used = 0u64;
    for _ in 0..count {
        let minus1 = r.read_ue()?;
        used = used.saturating_add(minus1 + 1);
        if used >= u64::from(total) {
            return Err(invalid("tiles that don't fit the picture"));
        }
        out.push(u16::try_from(minus1).unwrap_or(0));
    }
    Ok(out)
}

/// The deblocking control of a picture parameter set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deblocking {
    /// `deblocking_filter_override_enabled_flag`.
    pub deblocking_filter_override_enabled: bool,
    /// `pps_deblocking_filter_disabled_flag`.
    pub pps_deblocking_filter_disabled: bool,
    /// `pps_beta_offset_div2`, −6 to 6.
    pub pps_beta_offset_div2: i8,
    /// `pps_tc_offset_div2`, −6 to 6.
    pub pps_tc_offset_div2: i8,
}

/// Reads the deblocking control.
pub(super) fn deblocking(r: &mut BitReader<'_>) -> Result<Deblocking, Error> {
    let mut d = Deblocking {
        deblocking_filter_override_enabled: r.read_bit()?,
        pps_deblocking_filter_disabled: r.read_bit()?,
        pps_beta_offset_div2: 0,
        pps_tc_offset_div2: 0,
    };
    if !d.pps_deblocking_filter_disabled {
        d.pps_beta_offset_div2 = deblocking_offset(r.read_se()?)?;
        d.pps_tc_offset_div2 = deblocking_offset(r.read_se()?)?;
    }
    Ok(d)
}

/// A deblocking offset, −6 to 6.
pub(crate) fn deblocking_offset(value: i64) -> Result<i8, Error> {
    signed(value, -6, 6, "a deblocking offset outside −6 to 6")
}

/// A chroma QP offset, −12 to 12.
pub(crate) fn chroma_offset(value: i64) -> Result<i8, Error> {
    signed(value, -12, 12, "a chroma QP offset outside −12 to 12")
}

/// A signed value from `min` to `max`, which fit in 8 bits.
pub(crate) fn signed(value: i64, min: i64, max: i64, what: &'static str) -> Result<i8, Error> {
    if (min..=max).contains(&value) {
        Ok(i8::try_from(value).unwrap_or(0))
    } else {
        Err(invalid(what))
    }
}

/// The range extension of a picture parameter set (7.3.2.3.2).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PpsRangeExtension {
    /// `log2_max_transform_skip_block_size_minus2`, 0 when transform skipping is off.
    pub log2_max_transform_skip_block_size_minus2: u8,
    /// `cross_component_prediction_enabled_flag`, only in 4:4:4.
    pub cross_component_prediction_enabled: bool,
    /// The chroma QP offset list, if `chroma_qp_offset_list_enabled_flag` is set.
    pub chroma_qp_offset_list: Option<ChromaQpOffsetList>,
    /// `log2_sao_offset_scale_luma`, 0 to the luma bit depth less 10.
    pub log2_sao_offset_scale_luma: u8,
    /// `log2_sao_offset_scale_chroma`, 0 to the chroma bit depth less 10.
    pub log2_sao_offset_scale_chroma: u8,
}

/// A range extension's chroma QP offset list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChromaQpOffsetList {
    /// `diff_cu_chroma_qp_offset_depth`.
    pub diff_cu_chroma_qp_offset_depth: u8,
    /// `cb_qp_offset_list[ i ]`, 1 to 6 of them, −12 to 12.
    pub cb_qp_offset_list: Vec<i8>,
    /// `cr_qp_offset_list[ i ]`, as many.
    pub cr_qp_offset_list: Vec<i8>,
}

/// Reads `pps_range_extension( )`, its values bounded by `sps` and the rest of `pps`.
pub(super) fn range_extension(
    r: &mut BitReader<'_>,
    sps: &Sps,
    pps: &Pps,
) -> Result<PpsRangeExtension, Error> {
    let checked = Ranges::Checked;
    let mut e = PpsRangeExtension::default();
    if pps.transform_skip_enabled {
        let max = u8::try_from(sps.max_tb_log2_size().saturating_sub(2)).unwrap_or(0);
        e.log2_max_transform_skip_block_size_minus2 =
            checked.small(r.read_ue()?, max, "a transform skip block past the largest")?;
    }
    e.cross_component_prediction_enabled = r.read_bit()?;
    if e.cross_component_prediction_enabled && sps.chroma_array_type() != 3 {
        return Err(invalid("cross-component prediction outside 4:4:4"));
    }
    if r.read_bit()? {
        if sps.chroma_array_type() == 0 {
            return Err(invalid("chroma QP offsets without chroma"));
        }
        let max = sps.log2_diff_max_min_luma_coding_block_size;
        let depth = checked.small(r.read_ue()?, max, "a QP depth past the block")?;
        let len = checked.small(r.read_ue()?, 5, "a chroma QP offset list of more than 6")?;
        let mut list = ChromaQpOffsetList {
            diff_cu_chroma_qp_offset_depth: depth,
            ..ChromaQpOffsetList::default()
        };
        for _ in 0..=len {
            list.cb_qp_offset_list.push(chroma_offset(r.read_se()?)?);
            list.cr_qp_offset_list.push(chroma_offset(r.read_se()?)?);
        }
        e.chroma_qp_offset_list = Some(list);
    }
    let scale = |depth_minus8: u8| depth_minus8.saturating_sub(2);
    e.log2_sao_offset_scale_luma =
        checked.small(r.read_ue()?, scale(sps.bit_depth_luma_minus8), SAO)?;
    e.log2_sao_offset_scale_chroma =
        checked.small(r.read_ue()?, scale(sps.bit_depth_chroma_minus8), SAO)?;
    Ok(e)
}

const SAO: &str = "an SAO offset scale past the bit depth";
