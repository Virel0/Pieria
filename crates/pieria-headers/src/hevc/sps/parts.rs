//! The smaller structures of a sequence parameter set: sub-layer buffering (shared with the
//! video parameter set), PCM, candidate long-term pictures and the range extension.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::{Ranges, Sps};
use crate::small;

/// One sub-layer's buffering: `*_max_dec_pic_buffering_minus1[ i ]`,
/// `*_max_num_reorder_pics[ i ]` and `*_max_latency_increase_plus1[ i ]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SubLayerOrdering {
    /// The pictures the buffer holds, less one: 0 to 15.
    pub max_dec_pic_buffering_minus1: u8,
    /// How many pictures may come before another in decoding but after it in output.
    pub max_num_reorder_pics: u8,
    /// 0, or one more than the pictures that may follow another in decoding and come before it
    /// in output beyond the reorder count.
    pub max_latency_increase_plus1: u32,
}

impl SubLayerOrdering {
    /// `SpsMaxLatencyPictures` (7-9), if the latency is limited.
    pub fn max_latency_pictures(&self) -> Option<u64> {
        (self.max_latency_increase_plus1 != 0).then(|| {
            u64::from(self.max_num_reorder_pics) + u64::from(self.max_latency_increase_plus1) - 1
        })
    }
}

/// Reads the buffering of each sub-layer, the lower ones inferred from the highest's unless
/// `present`; checked, the pictures are at most 16 (the largest `MaxDpbSize`), the reorder
/// count at most the pictures less one, and neither falls from one sub-layer to the next.
pub(crate) fn ordering(
    r: &mut BitReader<'_>,
    present: bool,
    max_sub_layers_minus1: u8,
    ranges: Ranges,
) -> Result<Vec<SubLayerOrdering>, Error> {
    let count = usize::from(max_sub_layers_minus1.min(7)) + 1;
    let mut out: Vec<SubLayerOrdering> = Vec::with_capacity(count);
    for _ in if present { 0 } else { count - 1 }..count {
        let buffering = ranges.small(r.read_ue()?, 15, "a buffer of more than 16 pictures")?;
        let reorder = ranges.small(r.read_ue()?, buffering, REORDER)?;
        let latency = small(r.read_ue()?)?;
        ranges.check(latency != u32::MAX, "a latency past 2^32")?;
        if let Some(last) = out.last() {
            ranges.check(
                buffering >= last.max_dec_pic_buffering_minus1
                    && reorder >= last.max_num_reorder_pics,
                "a sub-layer with less buffering than the one below it",
            )?;
        }
        out.push(SubLayerOrdering {
            max_dec_pic_buffering_minus1: buffering,
            max_num_reorder_pics: reorder,
            max_latency_increase_plus1: latency,
        });
    }
    let highest = out.last().copied().unwrap_or_default();
    while out.len() < count {
        out.insert(0, highest);
    }
    Ok(out)
}

const REORDER: &str = "more pictures to reorder than the buffer holds";

/// The PCM fields of a sequence parameter set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    /// `pcm_sample_bit_depth_luma_minus1`, at most the luma bit depth less one.
    pub pcm_sample_bit_depth_luma_minus1: u8,
    /// `pcm_sample_bit_depth_chroma_minus1`, at most the chroma bit depth less one.
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    /// `log2_min_pcm_luma_coding_block_size_minus3`.
    pub log2_min_pcm_luma_coding_block_size_minus3: u8,
    /// `log2_diff_max_min_pcm_luma_coding_block_size`.
    pub log2_diff_max_min_pcm_luma_coding_block_size: u8,
    /// `pcm_loop_filter_disabled_flag`.
    pub pcm_loop_filter_disabled: bool,
}

/// Reads the PCM fields, checked against the bit depths and block sizes before them.
pub(super) fn pcm(r: &mut BitReader<'_>, s: &Sps, ranges: Ranges) -> Result<Pcm, Error> {
    let luma = u8::try_from(r.read_bits(4)?).unwrap_or(0);
    let chroma = u8::try_from(r.read_bits(4)?).unwrap_or(0);
    ranges.check(
        luma <= s.bit_depth_luma_minus8.saturating_add(7)
            && chroma <= s.bit_depth_chroma_minus8.saturating_add(7),
        "PCM samples deeper than the picture's",
    )?;
    let ctb = s.ctb_log2_size().min(5);
    let min = ranges.small(r.read_ue()?, 2, PCM_SIZE)?;
    let log2_min = u32::from(min) + 3;
    ranges.check(
        (s.min_cb_log2_size().min(5)..=ctb).contains(&log2_min),
        PCM_SIZE,
    )?;
    let diff = ranges.small(r.read_ue()?, 2, PCM_SIZE)?;
    ranges.check(log2_min + u32::from(diff) <= ctb, PCM_SIZE)?;
    Ok(Pcm {
        pcm_sample_bit_depth_luma_minus1: luma,
        pcm_sample_bit_depth_chroma_minus1: chroma,
        log2_min_pcm_luma_coding_block_size_minus3: min,
        log2_diff_max_min_pcm_luma_coding_block_size: diff,
        pcm_loop_filter_disabled: r.read_bit()?,
    })
}

const PCM_SIZE: &str = "PCM block sizes out of range";

/// A candidate long-term reference picture of a sequence parameter set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongTermRefPicSps {
    /// `lt_ref_pic_poc_lsb_sps[ i ]`.
    pub lt_ref_pic_poc_lsb_sps: u16,
    /// `used_by_curr_pic_lt_sps_flag[ i ]`.
    pub used_by_curr_pic_lt_sps: bool,
}

/// The range extension of a sequence parameter set (7.3.2.2.2): nine flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpsRangeExtension {
    /// `transform_skip_rotation_enabled_flag`.
    pub transform_skip_rotation_enabled: bool,
    /// `transform_skip_context_enabled_flag`.
    pub transform_skip_context_enabled: bool,
    /// `implicit_rdpcm_enabled_flag`.
    pub implicit_rdpcm_enabled: bool,
    /// `explicit_rdpcm_enabled_flag`.
    pub explicit_rdpcm_enabled: bool,
    /// `extended_precision_processing_flag`.
    pub extended_precision_processing: bool,
    /// `intra_smoothing_disabled_flag`.
    pub intra_smoothing_disabled: bool,
    /// `high_precision_offsets_enabled_flag`: weighted prediction offsets at full bit depth.
    pub high_precision_offsets_enabled: bool,
    /// `persistent_rice_adaptation_enabled_flag`.
    pub persistent_rice_adaptation_enabled: bool,
    /// `cabac_bypass_alignment_enabled_flag`.
    pub cabac_bypass_alignment_enabled: bool,
}

/// Reads `sps_range_extension( )`.
pub(super) fn range_extension(r: &mut BitReader<'_>) -> Result<SpsRangeExtension, Error> {
    Ok(SpsRangeExtension {
        transform_skip_rotation_enabled: r.read_bit()?,
        transform_skip_context_enabled: r.read_bit()?,
        implicit_rdpcm_enabled: r.read_bit()?,
        explicit_rdpcm_enabled: r.read_bit()?,
        extended_precision_processing: r.read_bit()?,
        intra_smoothing_disabled: r.read_bit()?,
        high_precision_offsets_enabled: r.read_bit()?,
        persistent_rice_adaptation_enabled: r.read_bit()?,
        cabac_bypass_alignment_enabled: r.read_bit()?,
    })
}
