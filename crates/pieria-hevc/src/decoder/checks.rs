//! What the decoder refuses as unsupported, checked as a picture begins: everything outside
//! the Main and Main 10 profiles' formats and tools.

use pieria_headers::hevc::{Pps, Sps};

use crate::error::{DecodeError, unsupported};

/// Refuses parameter sets asking for what the decoder doesn't do.
pub(super) fn supported(sps: &Sps, pps: &Pps) -> Result<(), DecodeError> {
    if sps.chroma_format_idc != 1 || sps.separate_colour_plane {
        return Err(unsupported("HEVC chroma formats other than 4:2:0"));
    }
    let depths = (sps.bit_depth_luma_minus8, sps.bit_depth_chroma_minus8);
    if depths != (0, 0) && depths != (2, 2) {
        return Err(unsupported("HEVC bit depths other than 8 and 10"));
    }
    let r = sps.range_extension.unwrap_or_default();
    let sequence_tools = [
        r.transform_skip_rotation_enabled,
        r.transform_skip_context_enabled,
        r.implicit_rdpcm_enabled,
        r.explicit_rdpcm_enabled,
        r.extended_precision_processing,
        r.intra_smoothing_disabled,
        r.high_precision_offsets_enabled,
        r.persistent_rice_adaptation_enabled,
        r.cabac_bypass_alignment_enabled,
    ];
    let picture_tools = pps.range_extension.as_ref().is_some_and(|r| {
        r.log2_max_transform_skip_block_size_minus2 != 0
            || r.cross_component_prediction_enabled
            || r.chroma_qp_offset_list.is_some()
            || r.log2_sao_offset_scale_luma != 0
            || r.log2_sao_offset_scale_chroma != 0
    });
    if sequence_tools.contains(&true) || picture_tools {
        return Err(unsupported("HEVC range extension tools"));
    }
    // The Main and Main 10 profiles have tiles or wavefronts, never both (A.3.2, A.3.3).
    if pps.tiles.is_some() && pps.entropy_coding_sync_enabled {
        return Err(unsupported("HEVC tiles together with wavefronts"));
    }
    // Profiles past the range extensions' (4 and 5) have tools the parameter sets are read past,
    // as screen content coding's: decoding their streams without them would give wrong pictures.
    let general = sps.profile_tier_level.general;
    if !(1..=5).any(|p| general.conforms_to(p)) {
        return Err(unsupported(
            "HEVC profiles other than the Main and range extensions ones",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
