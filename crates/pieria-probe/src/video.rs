//! A video stream's details from its codec's own headers: the parameter sets in an H.264 or
//! HEVC configuration record, or AV1's sequence header.

use pieria_headers::{Colour as HeaderColour, av1, config, h264, hevc, mpeg2};

use crate::report::{Chroma, Colour};

/// What a video codec's headers say.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Facts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sample_aspect_ratio: Option<(u32, u32)>,
    pub frame_rate: Option<(u64, u64)>,
    pub profile: Option<u32>,
    pub profile_name: Option<&'static str>,
    pub level: Option<u32>,
    pub bit_depth: Option<u8>,
    pub chroma: Option<Chroma>,
    pub colour: Option<Colour>,
    pub interlaced: Option<bool>,
    pub parameter_sets_in_stream_only: bool,
    pub reorder_frames: Option<u32>,
}

/// An H.264 configuration record's first sequence parameter set.
pub(crate) fn h264(record: &[u8]) -> Option<Facts> {
    let c = config::parse_avc_config(record).ok()?;
    h264_sps(c.sps.first()?)
}

/// An H.264 sequence parameter set: a whole NAL unit with its header.
pub(crate) fn h264_sps(nal: &[u8]) -> Option<Facts> {
    let sps = h264::parse_sps(nal).ok()?;
    let constrained = sps.constraint_flags & 0x40 != 0;
    Some(Facts {
        width: Some(sps.width),
        height: Some(sps.height),
        sample_aspect_ratio: sps.sample_aspect_ratio.map(|(w, h)| (w.into(), h.into())),
        frame_rate: sps
            .timing
            .filter(|(units, scale)| *units > 0 && *scale > 0)
            .map(|(units, scale)| (u64::from(scale), 2 * u64::from(units))),
        profile: Some(sps.profile_idc.into()),
        profile_name: h264_profile(sps.profile_idc, constrained),
        level: Some(sps.level_idc.into()),
        bit_depth: u8::try_from(sps.bit_depth_luma).ok(),
        chroma: chroma(sps.chroma_format_idc),
        colour: sps.colour.map(colour),
        interlaced: Some(!sps.frames_only),
        parameter_sets_in_stream_only: false,
        reorder_frames: sps.max_num_reorder_frames,
    })
}

/// An HEVC configuration record's first sequence parameter set; a record with none leaves its
/// parameter sets to the stream.
pub(crate) fn hevc(record: &[u8], frame: Option<&[u8]>) -> Option<Facts> {
    let c = config::parse_hevc_config(record).ok()?;
    if let Some(unit) = c.units(33).next() {
        return hevc_sps(unit);
    }
    // A record with no parameter sets leaves them to the stream: the first frame has them, as
    // NAL units each after a length of the record's size.
    let from_frame = frame.and_then(|f| {
        length_prefixed(f, usize::from(c.nal_length_size))
            .find(|u| u.first().is_some_and(|b| (b >> 1) & 0x3F == 33))
            .and_then(hevc_sps)
    });
    Some(Facts {
        parameter_sets_in_stream_only: true,
        ..from_frame.unwrap_or_default()
    })
}

/// The NAL units in `data`, each after a big-endian length of `size` bytes, as far as the
/// lengths lead.
fn length_prefixed(data: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let (length, after) = rest
            .split_at_checked(size)
            .filter(|_| (1..=4).contains(&size))?;
        let n = length
            .iter()
            .fold(0usize, |n, &b| (n << 8) | usize::from(b));
        let (unit, after) = after.split_at_checked(n)?;
        rest = after;
        Some(unit)
    })
}

/// An HEVC sequence parameter set: a whole NAL unit with its header.
pub(crate) fn hevc_sps(nal: &[u8]) -> Option<Facts> {
    let sps = hevc::parse_sps(nal).ok()?;
    Some(Facts {
        width: Some(sps.width),
        height: Some(sps.height),
        sample_aspect_ratio: sps.sample_aspect_ratio.map(|(w, h)| (w.into(), h.into())),
        frame_rate: None,
        profile: Some(sps.profile_idc.into()),
        profile_name: hevc_profile(sps.profile_idc),
        level: Some(sps.level_idc.into()),
        bit_depth: u8::try_from(sps.bit_depth_luma).ok(),
        chroma: chroma(sps.chroma_format_idc),
        colour: sps.colour.map(colour),
        interlaced: (sps.interlaced_source || sps.progressive_source)
            .then_some(sps.interlaced_source && !sps.progressive_source),
        parameter_sets_in_stream_only: false,
        reorder_frames: Some(sps.max_num_reorder_pics),
    })
}

/// AV1's sequence header: from the configuration record's OBUs, else from `frame`'s.
pub(crate) fn av1(record: &[u8], frame: Option<&[u8]>) -> Option<Facts> {
    let from_record = av1::parse_av1_config(record)
        .ok()
        .and_then(|c| av1::find_sequence_header(&c.config_obus).ok().flatten());
    let s = from_record.or_else(|| av1::find_sequence_header(frame?).ok().flatten())?;
    let chroma = match (s.monochrome, s.subsampling_x, s.subsampling_y) {
        (true, ..) => Chroma::Monochrome,
        (_, true, true) => Chroma::Yuv420,
        (_, true, false) => Chroma::Yuv422,
        _ => Chroma::Yuv444,
    };
    Some(Facts {
        width: Some(s.width),
        height: Some(s.height),
        sample_aspect_ratio: None,
        frame_rate: s
            .timing
            .filter(|(units, scale)| *units > 0 && *scale > 0)
            .map(|(units, scale)| (u64::from(scale), u64::from(units))),
        profile: Some(s.profile.into()),
        profile_name: AV1_PROFILES.get(usize::from(s.profile)).copied(),
        level: Some(s.level.into()),
        bit_depth: Some(s.bit_depth),
        chroma: Some(chroma),
        colour: Some(colour(s.colour)),
        interlaced: Some(false),
        parameter_sets_in_stream_only: false,
        reorder_frames: None,
    })
}

/// MPEG-2 video's sequence header and extensions, and its first picture's coding extension,
/// wherever `data` has them: a transport stream's first packet, or Matroska's or MP4's setup
/// data followed by the first frame. MPEG-2 has no range flag, so the range isn't told.
pub(crate) fn mpeg2(data: &[u8]) -> Option<Facts> {
    let s = mpeg2::find_sequence(data).ok()??;
    let pl = s.profile_and_level;
    Some(Facts {
        width: Some(s.width),
        height: Some(s.height),
        sample_aspect_ratio: s.sample_aspect_ratio(),
        frame_rate: s.frame_rate.map(|(n, d)| (u64::from(n), u64::from(d))),
        profile: pl
            .filter(|p| p & 0x80 == 0)
            .map(|p| u32::from((p >> 4) & 7)),
        profile_name: pl.and_then(mpeg2::profile_name),
        level: pl.map(|p| u32::from(p & 0x0F)),
        bit_depth: None,
        chroma: match s.chroma_format {
            Some(1) => Some(Chroma::Yuv420),
            Some(2) => Some(Chroma::Yuv422),
            _ => None,
        },
        colour: s.colour.map(|(primaries, transfer, matrix)| Colour {
            primaries,
            transfer,
            matrix,
            full_range: None,
        }),
        interlaced: s.interlaced(),
        parameter_sets_in_stream_only: false,
        // Every encode observed had low delay clear and ffprobe's one frame held back.
        reorder_frames: (s.low_delay == Some(false)).then_some(1),
    })
}

/// AV1's profile names, by its `seq_profile` (the AV1 specification, annex A).
const AV1_PROFILES: [&str; 3] = ["Main", "High", "Professional"];

/// H.264's profile names (ITU-T H.264, annex A).
fn h264_profile(idc: u8, constrained: bool) -> Option<&'static str> {
    Some(match (idc, constrained) {
        (66, true) => "Constrained Baseline",
        (66, false) => "Baseline",
        (77, _) => "Main",
        (88, _) => "Extended",
        (100, _) => "High",
        (110, _) => "High 10",
        (122, _) => "High 4:2:2",
        (244, _) => "High 4:4:4 Predictive",
        (44, _) => "CAVLC 4:4:4 Intra",
        _ => return None,
    })
}

/// HEVC's profile names (ITU-T H.265, annex A).
fn hevc_profile(idc: u8) -> Option<&'static str> {
    Some(match idc {
        1 => "Main",
        2 => "Main 10",
        3 => "Main Still Picture",
        4 => "Format range extensions",
        _ => return None,
    })
}

fn chroma(idc: u32) -> Option<Chroma> {
    Some(match idc {
        0 => Chroma::Monochrome,
        1 => Chroma::Yuv420,
        2 => Chroma::Yuv422,
        3 => Chroma::Yuv444,
        _ => return None,
    })
}

fn colour(c: HeaderColour) -> Colour {
    Colour {
        primaries: c.primaries,
        transfer: c.transfer,
        matrix: c.matrix,
        full_range: Some(c.full_range),
    }
}

/// Every profile name the functions above give: H.264's and HEVC's (annex A), AV1's, and
/// MPEG-2's as observed.
#[cfg(any(feature = "serde", test))]
pub(crate) const PROFILE_NAMES: [&str; 15] = [
    "Constrained Baseline",
    "Baseline",
    "Main",
    "Extended",
    "High",
    "High 10",
    "High 4:2:2",
    "High 4:4:4 Predictive",
    "CAVLC 4:4:4 Intra",
    "Main 10",
    "Main Still Picture",
    "Format range extensions",
    "Professional",
    "Simple",
    "4:2:2",
];

/// A profile name read back from a report: the same name from [`PROFILE_NAMES`], as only those
/// are written; any other gives none.
#[cfg(feature = "serde")]
pub(crate) fn deserialize_profile_name<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<&'static str>, D::Error> {
    let name: Option<String> = serde::Deserialize::deserialize(d)?;
    Ok(name.and_then(|n| PROFILE_NAMES.iter().find(|&&known| known == n).copied()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_name_given_is_listed() {
        let given = (0..=u8::MAX)
            .flat_map(|idc| {
                [
                    h264_profile(idc, true),
                    h264_profile(idc, false),
                    hevc_profile(idc),
                ]
            })
            .flatten()
            .chain(AV1_PROFILES)
            .chain((0..=u8::MAX).filter_map(mpeg2::profile_name));
        for name in given {
            assert!(PROFILE_NAMES.contains(&name), "{name}");
        }
    }
}
