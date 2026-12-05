//! HEVC sequence parameter sets (ITU-T H.265, clause 7.3.2.2.1), read as far as the colour
//! description at the start of their VUI (annex E.2.1).

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::nal::rbsp;
use crate::{Colour, byte, invalid, small, vui};

/// The NAL unit type of a sequence parameter set.
const SPS: u8 = 33;

/// What an HEVC sequence parameter set says about the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HevcSps {
    /// The profile space (0 for every profile H.265 defines).
    pub profile_space: u8,
    /// Whether the level is in the High tier.
    pub high_tier: bool,
    /// The profile: 1 Main, 2 Main 10, 3 Main Still Picture, 4 range extensions…
    pub profile_idc: u8,
    /// The profiles the stream also conforms to, profile 0 in the top bit.
    pub compatibility_flags: u32,
    /// Whether the source is progressive, as the stream says.
    pub progressive_source: bool,
    /// Whether the source is interlaced, as the stream says.
    pub interlaced_source: bool,
    /// The level, times thirty: 153 is level 5.1.
    pub level_idc: u8,
    /// Its ID.
    pub id: u32,
    /// 0 monochrome, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub chroma_format_idc: u32,
    /// Bits per luma sample.
    pub bit_depth_luma: u32,
    /// Bits per chroma sample.
    pub bit_depth_chroma: u32,
    /// Width of the pictures output, after the conformance window.
    pub width: u32,
    /// Height of the pictures output, after the conformance window.
    pub height: u32,
    /// The sample aspect ratio, if the VUI gives one.
    pub sample_aspect_ratio: Option<(u16, u16)>,
    /// Colour description and range, if the VUI gives them.
    pub colour: Option<Colour>,
    /// How many pictures may come before another in decoding but after it in output, for the
    /// highest sub-layer: `sps_max_num_reorder_pics`.
    pub max_num_reorder_pics: u32,
}

/// Whether the Annex B data `start` begins a picture decoding can start from: an IRAP picture,
/// whose NAL unit types are 16 to 21 (BLA, IDR and CRA, table 7-1).
pub fn starts_keyframe(start: &[u8]) -> bool {
    crate::nal::annex_b(start).iter().any(|unit| {
        unit.first()
            .is_some_and(|b| (16..=21).contains(&((b >> 1) & 0x3F)))
    })
}

/// Reads the sequence parameter set in `nal`, a whole NAL unit with its two-byte header.
pub fn parse_sps(nal: &[u8]) -> Result<HevcSps, Error> {
    let [header, _, payload @ ..] = nal else {
        return Err(Error::Truncated { at: 0 });
    };
    if (header >> 1) & 0x3F != SPS {
        return Err(invalid("a NAL unit that isn't a sequence parameter set"));
    }
    let data = rbsp(payload);
    let mut r = BitReader::new(&data);
    r.skip_bits(4)?; // sps_video_parameter_set_id
    let sub_layers = u32::try_from(r.read_bits(3)?).unwrap_or(0);
    r.skip_bits(1)?; // sps_temporal_id_nesting_flag
    let mut s = profile_tier_level(&mut r, sub_layers)?;
    s.id = small(r.read_ue()?)?;
    s.chroma_format_idc = small(r.read_ue()?)?;
    let separate_planes = s.chroma_format_idc == 3 && r.read_bit()?;
    let width = small(r.read_ue()?)?;
    let height = small(r.read_ue()?)?;
    let window = if r.read_bit()? {
        [r.read_ue()?, r.read_ue()?, r.read_ue()?, r.read_ue()?]
    } else {
        [0; 4]
    };
    let chroma_array_type = if separate_planes {
        0
    } else {
        s.chroma_format_idc
    };
    (s.width, s.height) = conformance(width, height, chroma_array_type, window)?;
    s.bit_depth_luma = small(r.read_ue()?)?.saturating_add(8);
    s.bit_depth_chroma = small(r.read_ue()?)?.saturating_add(8);
    let poc_lsb_bits = small(r.read_ue()?)?.saturating_add(4);
    s.max_num_reorder_pics = skip_to_vui(&mut r, sub_layers, poc_lsb_bits)?;
    if r.read_bit()? {
        (s.sample_aspect_ratio, s.colour) = vui::picture(&mut r)?;
    }
    Ok(s)
}

/// The profile, tier and level (7.3.3), stepping over sub-layers' own.
fn profile_tier_level(r: &mut BitReader<'_>, sub_layers: u32) -> Result<HevcSps, Error> {
    let profile_space = u8::try_from(r.read_bits(2)?).unwrap_or(0);
    let high_tier = r.read_bit()?;
    let profile_idc = u8::try_from(r.read_bits(5)?).unwrap_or(0);
    let compatibility_flags = u32::try_from(r.read_bits(32)?).unwrap_or(0);
    let progressive_source = r.read_bit()?;
    let interlaced_source = r.read_bit()?;
    // Two more flags, then 43 bits whose meaning depends on the profile but whose length
    // doesn't, then one more bit.
    r.skip_bits(2 + 43 + 1)?;
    let level_idc = byte(r)?;
    let mut present = Vec::new();
    for _ in 0..sub_layers {
        present.push((r.read_bit()?, r.read_bit()?));
    }
    if sub_layers > 0 {
        r.skip_bits(2 * u64::from(8 - sub_layers))?; // reserved_zero_2bits
    }
    for (profile, level) in present {
        r.skip_bits(if profile { 88 } else { 0 } + if level { 8 } else { 0 })?;
    }
    Ok(HevcSps {
        profile_space,
        high_tier,
        profile_idc,
        compatibility_flags,
        progressive_source,
        interlaced_source,
        level_idc,
        id: 0,
        chroma_format_idc: 0,
        bit_depth_luma: 0,
        bit_depth_chroma: 0,
        width: 0,
        height: 0,
        sample_aspect_ratio: None,
        colour: None,
        max_num_reorder_pics: 0,
    })
}

/// The size after the conformance window, whose offsets count chroma samples (table 6-1).
fn conformance(
    width: u32,
    height: u32,
    chroma_array_type: u32,
    [l, r, t, b]: [u64; 4],
) -> Result<(u32, u32), Error> {
    let (sub_width, sub_height) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let fit = |full: u32, unit: u64, a: u64, b: u64| {
        a.checked_add(b)
            .and_then(|sum| sum.checked_mul(unit))
            .and_then(|crop| u64::from(full).checked_sub(crop))
            .filter(|&size| size > 0)
            .and_then(|size| u32::try_from(size).ok())
            .ok_or(invalid("a conformance window that leaves no picture"))
    };
    Ok((fit(width, sub_width, l, r)?, fit(height, sub_height, t, b)?))
}

/// Steps over everything between the bit depths and the VUI flag, keeping the highest
/// sub-layer's `sps_max_num_reorder_pics`.
fn skip_to_vui(r: &mut BitReader<'_>, sub_layers: u32, poc_lsb_bits: u32) -> Result<u32, Error> {
    let ordering_for_all = r.read_bit()?;
    let mut reorder = 0;
    for _ in if ordering_for_all { 0 } else { sub_layers }..=sub_layers {
        r.read_ue()?; // sps_max_dec_pic_buffering_minus1
        reorder = small(r.read_ue()?)?;
        r.read_ue()?; // sps_max_latency_increase_plus1
    }
    for _ in 0..6 {
        r.read_ue()?; // coding block, transform block and hierarchy sizes
    }
    if r.read_bit()? && r.read_bit()? {
        scaling_list_data(r)?;
    }
    r.skip_bits(2)?; // amp_enabled_flag, sample_adaptive_offset_enabled_flag
    if r.read_bit()? {
        r.skip_bits(8)?; // PCM sample bit depths
        r.read_ue()?;
        r.read_ue()?;
        r.skip_bits(1)?;
    }
    short_term_ref_pic_sets(r)?;
    if r.read_bit()? {
        let count = r.read_ue()?;
        // lt_ref_pic_poc_lsb_sps (as many bits as the POC LSBs) and a flag, per picture.
        if count > 32 {
            return Err(invalid("more than 32 long-term reference pictures"));
        }
        r.skip_bits(count * (u64::from(poc_lsb_bits) + 1))?;
    }
    r.skip_bits(2)?; // sps_temporal_mvp_enabled_flag, strong_intra_smoothing_enabled_flag
    Ok(reorder)
}

/// Steps over the scaling lists (7.3.4).
fn scaling_list_data(r: &mut BitReader<'_>) -> Result<(), Error> {
    for size_id in 0..4u32 {
        let step = if size_id == 3 { 3 } else { 1 };
        for _ in (0..6).step_by(step) {
            if !r.read_bit()? {
                r.read_ue()?; // scaling_list_pred_matrix_id_delta
                continue;
            }
            if size_id > 1 {
                r.read_se()?; // scaling_list_dc_coef_minus8
            }
            for _ in 0..(1u32 << (4 + (size_id << 1))).min(64) {
                r.read_se()?; // scaling_list_delta_coef
            }
        }
    }
    Ok(())
}

/// Steps over the short-term reference picture sets (7.3.7), keeping each set's picture order
/// differences, as a set predicted from an earlier one takes its length from them (7-61, 7-62).
fn short_term_ref_pic_sets(r: &mut BitReader<'_>) -> Result<(), Error> {
    let count = r.read_ue()?;
    // H.265 allows 0 to 64 sets, and no more than 16 pictures in one.
    if count > 64 {
        return Err(invalid("more than 64 short-term reference picture sets"));
    }
    let mut sets: Vec<(Vec<i64>, Vec<i64>)> = Vec::new();
    for idx in 0..count {
        let predicted = idx != 0 && r.read_bit()?;
        let set = if predicted {
            predicted_set(r, &sets)?
        } else {
            explicit_set(r)?
        };
        if set.0.len() + set.1.len() > 16 {
            return Err(invalid(
                "a short-term reference picture set of more than 16 pictures",
            ));
        }
        sets.push(set);
    }
    Ok(())
}

/// A set given in full: its negative and positive picture order differences (7-67 to 7-70).
fn explicit_set(r: &mut BitReader<'_>) -> Result<(Vec<i64>, Vec<i64>), Error> {
    let negatives = r.read_ue()?;
    let positives = r.read_ue()?;
    if negatives + positives > 16 {
        return Err(invalid(
            "a short-term reference picture set of more than 16 pictures",
        ));
    }
    let mut read = |count: u64, sign: i64| -> Result<Vec<i64>, Error> {
        let mut poc = 0i64;
        let mut out = Vec::new();
        for _ in 0..count {
            let delta = i64::try_from(r.read_ue()?)
                .unwrap_or(i64::MAX)
                .saturating_add(1);
            poc = poc.saturating_add(sign * delta);
            out.push(poc);
            r.skip_bits(1)?; // used_by_curr_pic flag
        }
        Ok(out)
    };
    let s0 = read(negatives, -1)?;
    let s1 = read(positives, 1)?;
    Ok((s0, s1))
}

/// A set predicted from the one before it (the SPS's sets never name another), derived as
/// equations 7-61 and 7-62 do.
fn predicted_set(
    r: &mut BitReader<'_>,
    sets: &[(Vec<i64>, Vec<i64>)],
) -> Result<(Vec<i64>, Vec<i64>), Error> {
    let (ref_s0, ref_s1) = sets
        .last()
        .ok_or(invalid("a predicted set with nothing to predict from"))?;
    let sign = if r.read_bit()? { -1 } else { 1 };
    let delta_rps = sign
        * i64::try_from(r.read_ue()?)
            .unwrap_or(i64::MAX)
            .saturating_add(1);
    let entries = ref_s0.len() + ref_s1.len();
    // For each entry of the reference set and then deltaRps itself, whether the new set keeps
    // it: used_by_curr_pic_flag, or else use_delta_flag, which is only present (and otherwise
    // inferred to be 1) when the first is 0.
    let mut kept = Vec::with_capacity(entries + 1);
    for _ in 0..=entries {
        let used_by_curr = r.read_bit()?;
        kept.push(used_by_curr || r.read_bit()?);
    }
    let included = |j: usize| kept.get(j).copied().unwrap_or(true);
    let n0 = ref_s0.len();
    let mut s0 = Vec::new();
    let mut s1 = Vec::new();
    for (j, d) in ref_s1.iter().enumerate().rev() {
        let poc = d.saturating_add(delta_rps);
        if poc < 0 && included(n0 + j) {
            s0.push(poc);
        }
    }
    if delta_rps < 0 && included(entries) {
        s0.push(delta_rps);
    }
    for (j, d) in ref_s0.iter().enumerate() {
        let poc = d.saturating_add(delta_rps);
        if poc < 0 && included(j) {
            s0.push(poc);
        }
    }
    for (j, d) in ref_s0.iter().enumerate().rev() {
        let poc = d.saturating_add(delta_rps);
        if poc > 0 && included(j) {
            s1.push(poc);
        }
    }
    if delta_rps > 0 && included(entries) {
        s1.push(delta_rps);
    }
    for (j, d) in ref_s1.iter().enumerate() {
        let poc = d.saturating_add(delta_rps);
        if poc > 0 && included(n0 + j) {
            s1.push(poc);
        }
    }
    Ok((s0, s1))
}

#[cfg(test)]
mod tests;
