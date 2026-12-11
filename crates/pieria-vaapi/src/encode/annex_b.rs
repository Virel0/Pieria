//! Checks on what the driver wrote, for each codec: a picture's NAL units, and parameter sets the
//! driver wrote itself.

use pieria_core::Limits;
use pieria_gpu::encode::Settings;
use pieria_headers::hevc::parse_sequence;
use pieria_headers::nal::annex_b;

use super::error::EncodeError;
use super::hevc::{IDR_W_RADL, PPS, SPS, VPS};
use super::plan::Codec;

/// The NAL unit type of `unit`, from its header.
fn nal_type(codec: Codec, unit: &[u8]) -> Option<u8> {
    let first = *unit.first()?;
    Some(if codec.is_hevc() {
        (first >> 1) & 0x3f
    } else {
        first & 0x1f
    })
}

/// Whether `unit` is a parameter set: H.264's SPS or PPS, H.265's VPS, SPS or PPS.
pub(crate) fn is_parameter_set(codec: Codec, unit: &[u8]) -> bool {
    match (codec.is_hevc(), nal_type(codec, unit)) {
        (true, Some(t)) => matches!(t, VPS | SPS | PPS),
        (false, Some(t)) => matches!(t, 7 | 8),
        (_, None) => false,
    }
}

/// Checks one picture's bitstream: Annex B from its first byte, with at least one slice, every
/// slice of an IDR picture if `idr` and of a picture that isn't random access otherwise.
pub(crate) fn check_picture(codec: Codec, data: &[u8], idr: bool) -> Result<(), EncodeError> {
    if !codec.is_hevc() {
        return pieria_gpu::encode::check_picture(data, idr).map_err(|e| match e {
            pieria_gpu::encode::EncodeError::Output(what) => EncodeError::Output(what),
            _ => EncodeError::Output("a picture that can't be read"),
        });
    }
    let zeros = data.iter().take_while(|&&b| b == 0).count();
    if zeros < 2 || data.get(zeros) != Some(&1) {
        return Err(EncodeError::Output("a picture without a start code"));
    }
    let mut slices = 0u32;
    for unit in annex_b(data) {
        let Some(t) = nal_type(codec, unit).filter(|&t| t < 32) else {
            continue;
        };
        // IDR_W_RADL and IDR_N_LP for an IDR picture; the non-random-access types otherwise.
        let fits = if idr {
            matches!(t, IDR_W_RADL | 20)
        } else {
            t <= 9
        };
        if !fits {
            return Err(EncodeError::Output("a slice of the wrong kind"));
        }
        slices += 1;
    }
    if slices == 0 {
        return Err(EncodeError::Output("a picture without a slice"));
    }
    Ok(())
}

/// Checks parameter sets the driver wrote, `sets` as Annex B: they must describe pictures of
/// `settings`' size in `codec`'s profile, 4:2:0, at its bit depth.
pub(crate) fn check_driver_sets(
    codec: Codec,
    sets: &[u8],
    settings: &Settings,
) -> Result<(), EncodeError> {
    if !codec.is_hevc() {
        return pieria_gpu::encode::parameter_sets(sets, settings)
            .map(|_| ())
            .map_err(|_| EncodeError::Output("an SPS for another profile, format or size"));
    }
    let depth = if codec == Codec::Hevc10 { 2 } else { 0 };
    let profile = if codec == Codec::Hevc10 { 2 } else { 1 };
    let sps = annex_b(sets)
        .into_iter()
        .find(|u| nal_type(codec, u) == Some(SPS))
        .ok_or(EncodeError::Output("parameter sets without an SPS"))?;
    let parsed = parse_sequence(sps, &Limits::default())
        .map_err(|_| EncodeError::Output("an SPS that can't be read"))?;
    let expected = parsed.profile_tier_level.general.profile_idc == profile
        && parsed.chroma_format_idc == 1
        && parsed.bit_depth_luma_minus8 == depth
        && parsed.bit_depth_chroma_minus8 == depth
        && parsed.cropped_size() == (settings.width, settings.height);
    if !expected {
        return Err(EncodeError::Output(
            "an SPS for another profile, format or size",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDR: &[u8] = &[0, 0, 0, 1, 0x26, 0x01, 0xaf];
    const TRAIL: &[u8] = &[0, 0, 0, 1, 0x02, 0x01, 0xd0];
    const CRA: &[u8] = &[0, 0, 1, 0x2a, 0x01, 0xaf];

    #[test]
    fn checks_hevc_slices_by_kind() {
        assert_eq!(check_picture(Codec::Hevc, IDR, true), Ok(()));
        assert_eq!(check_picture(Codec::Hevc, TRAIL, false), Ok(()));
        let wrong = Err(EncodeError::Output("a slice of the wrong kind"));
        assert_eq!(check_picture(Codec::Hevc, TRAIL, true), wrong);
        assert_eq!(check_picture(Codec::Hevc, CRA, false), wrong);
        assert_eq!(
            check_picture(Codec::Hevc, &[0, 0, 1, 0x40, 0x01, 0x0c], true),
            Err(EncodeError::Output("a picture without a slice"))
        );
        assert!(check_picture(Codec::Hevc10, &IDR[4..], true).is_err());
    }

    #[test]
    fn tells_parameter_sets_apart_by_codec() {
        assert!(is_parameter_set(Codec::Hevc, &[0x40, 0x01]));
        assert!(is_parameter_set(Codec::Hevc10, &[0x44, 0x01]));
        assert!(!is_parameter_set(Codec::Hevc, &[0x26, 0x01]));
        assert!(is_parameter_set(Codec::H264, &[0x67]));
        assert!(!is_parameter_set(Codec::H264, &[0x65]));
        assert!(!is_parameter_set(Codec::H264, &[]));
    }
}
