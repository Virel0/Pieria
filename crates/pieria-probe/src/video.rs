//! A video stream's details from its codec's own headers: the parameter sets in an H.264 or
//! HEVC configuration record, AV1's, MPEG-2's or VC-1's sequence header, VC-1's `STRUCT_C`, or
//! VP9's first key frame.

use pieria_headers::{
    Colour as HeaderColour, av1, config, h264, hevc, mpeg2, mpeg4, vc1, vp8, vp9,
};

use crate::Codec;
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
    pub frames_only: bool,
    pub parameter_sets_in_stream_only: bool,
    pub reorder_frames: Option<u32>,
}

/// An H.264 configuration record's first sequence parameter set; a record with none leaves its
/// parameter sets to the stream, where the first frame has them, as NAL units each after a
/// length of the record's size.
pub(crate) fn h264(record: &[u8], frame: Option<&[u8]>) -> Option<Facts> {
    let c = config::parse_avc_config(record).ok()?;
    let first = length_prefixed(frame.unwrap_or_default(), usize::from(c.nal_length_size));
    let sets = c.sps.iter().chain(&c.pps).map(Vec::as_slice);
    let facts = h264_units(sets.chain(first));
    if !c.sps.is_empty() {
        return facts;
    }
    Some(Facts {
        parameter_sets_in_stream_only: true,
        ..facts.unwrap_or_default()
    })
}

/// The NAL units an H.264 stream starts with: its first sequence parameter set, whether its
/// first picture is shown as fields, where the set leaves that open, and whether all of its sets leave it
/// closed.
pub(crate) fn h264_units<'a>(units: impl Iterator<Item = &'a [u8]> + Clone) -> Option<Facts> {
    let sets = units.clone();
    let mut sets = sets.filter(|u| u.first().is_some_and(|b| b & 0x1F == 7));
    let facts = sets.clone().find_map(h264_sps)?;
    Some(Facts {
        frames_only: sets.all(|set| h264_sps(set).is_some_and(|set| set.frames_only)),
        interlaced: h264::shown_as_fields(units).or(facts.interlaced),
        ..facts
    })
}

/// An H.264 sequence parameter set: a whole NAL unit with its header.
fn h264_sps(nal: &[u8]) -> Option<Facts> {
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
        frames_only: sps.frames_only,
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
pub(crate) fn length_prefixed(data: &[u8], size: usize) -> impl Iterator<Item = &[u8]> + Clone {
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
        frame_rate: sps
            .timing
            .filter(|(units, scale)| *units > 0 && *scale > 0)
            .map(|(units, scale)| (u64::from(scale), u64::from(units))),
        profile: Some(sps.profile_idc.into()),
        profile_name: hevc_profile(sps.profile_idc),
        level: Some(sps.level_idc.into()),
        bit_depth: u8::try_from(sps.bit_depth_luma).ok(),
        chroma: chroma(sps.chroma_format_idc),
        colour: sps.colour.map(colour),
        interlaced: (sps.interlaced_source || sps.progressive_source)
            .then_some(sps.interlaced_source && !sps.progressive_source),
        frames_only: false,
        parameter_sets_in_stream_only: false,
        reorder_frames: Some(sps.max_num_reorder_pics),
    })
}

/// AV1's sequence header: from the configuration record's OBUs, else from `frame`'s.
pub(crate) fn av1(record: &[u8], frame: Option<&[u8]>) -> Option<Facts> {
    let config = av1::parse_av1_config(record).ok();
    let from_record = config
        .as_ref()
        .and_then(|c| av1::find_sequence_header(&c.config_obus).ok().flatten());
    // A record without a sequence header leaves it to the stream.
    let in_stream_only = config.is_some() && from_record.is_none();
    let Some(s) = from_record.or_else(|| av1::find_sequence_header(frame?).ok().flatten()) else {
        // No frame read, or none with a sequence header: the record still says where it is.
        return in_stream_only.then(|| Facts {
            parameter_sets_in_stream_only: true,
            ..Facts::default()
        });
    };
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
        frames_only: false,
        parameter_sets_in_stream_only: in_stream_only,
        reorder_frames: None,
    })
}

/// What VP8 always is, 4:2:0 at 8 bits, and from its first frame, if it reads and is a key frame,
/// the version of the format it's in as its profile, and its size (RFC 6386, 9.1). The colour is the
/// container's.
pub(crate) fn vp8(frame: Option<&[u8]>) -> Facts {
    let tag = frame.and_then(|f| vp8::FrameTag::read(f).ok());
    let size = tag.and_then(|t| t.size);
    Facts {
        width: size.map(|s| s.width),
        height: size.map(|s| s.height),
        profile: size.and(tag).map(|t| t.version.into()),
        bit_depth: Some(8),
        chroma: Some(Chroma::Yuv420),
        ..Facts::default()
    }
}

/// VP9's first key frame, in `frame`, a frame or superframe as a container stores it: its
/// profile, bit depth, chroma format and colour configuration (VP9 Bitstream & Decoding Process
/// Specification v0.7, 6.2 and 6.2.2), read by `pieria-headers`, with what the frame leaves out
/// taken from `container`, the container's colour description ([`vp9::ColorConfig::colour`]):
/// the primaries and transfer, and the matrix where `color_space` is unknown or reserved. None
/// where no frame reads, or the first isn't a key frame.
pub(crate) fn vp9(frame: Option<&[u8]>, container: Option<Colour>) -> Option<Facts> {
    let mut stream = vp9::Stream::new();
    let header = vp9::frames(frame?)
        .ok()?
        .into_iter()
        .find_map(|f| match stream.frame(f) {
            Ok(Some(vp9::Frame::Decode { header, .. })) => Some(header),
            _ => None,
        })?;
    let outside = container.map(|c| [c.primaries, c.transfer, c.matrix]);
    let color = header.color;
    Some(Facts {
        colour: Some(colour(color.colour(outside))),
        ..vp9_format(header.profile, color.bit_depth, Some(color.subsampling))
    })
}

/// What MP4's VP9 configuration record says, for a stream whose first frame doesn't: all but the
/// colour, which is the container's.
pub(crate) fn vp9_config(c: &vp9::VpConfig) -> Facts {
    vp9_format(c.profile, c.bit_depth, c.subsampling)
}

/// VP9's profile, bit depth and chroma format, from `subsampling_x` and `subsampling_y`; 4:4:0
/// has no name in the report.
fn vp9_format(profile: u8, bit_depth: u8, subsampling: Option<[bool; 2]>) -> Facts {
    Facts {
        profile: Some(profile.into()),
        profile_name: VP9_PROFILES.get(usize::from(profile)).copied(),
        bit_depth: Some(bit_depth),
        chroma: match subsampling {
            Some([true, true]) => Some(Chroma::Yuv420),
            Some([true, false]) => Some(Chroma::Yuv422),
            Some([false, false]) => Some(Chroma::Yuv444),
            Some([false, true]) | None => None,
        },
        ..Facts::default()
    }
}

/// MPEG-1 or MPEG-2 video's sequence header and extensions, and its first picture's coding extension,
/// wherever `data` has them: a transport stream's first packet, or Matroska's or MP4's setup
/// data followed by the first frame. Neither has a range flag, so the range isn't told.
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
            // All MPEG-1 has.
            _ if s.mpeg1 == Some(true) => Some(Chroma::Yuv420),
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
        frames_only: false,
        parameter_sets_in_stream_only: false,
        // Every encode observed had low delay clear, or was MPEG-1, and ffprobe's one frame held
        // back.
        reorder_frames: (s.low_delay == Some(false) || s.mpeg1 == Some(true)).then_some(1),
    })
}

/// What the layer header in `data` says of an MPEG-4 Part 2 stream: its size, shape, colours and
/// whether it may be interlaced. The profile, and whether frames are shown out of order, aren't given.
pub(crate) fn mpeg4(data: &[u8]) -> Option<Facts> {
    let s = mpeg4::find_layer(data)?;
    Some(Facts {
        width: Some(s.width),
        height: Some(s.height),
        sample_aspect_ratio: s.sample_aspect_ratio,
        chroma: Some(Chroma::Yuv420),
        colour: s.colour.map(|(primaries, transfer, matrix)| Colour {
            primaries,
            transfer,
            matrix,
            full_range: s.full_range,
        }),
        interlaced: Some(s.interlaced),
        ..Facts::default()
    })
}

/// MPEG-1 or MPEG-2 video, as the sequence header in `data` says; `named` where it doesn't, as
/// containers' codes and stream types for one are put on the other too
/// (`docs/observations/mpeg1.md`).
pub(crate) fn mpeg_video(named: Codec, data: &[u8]) -> Codec {
    let sequence = mpeg2::find_sequence(data).ok().flatten();
    match sequence.and_then(|s| s.mpeg1) {
        Some(true) => Codec::Mpeg1Video,
        Some(false) => Codec::Mpeg2Video,
        None => named,
    }
}

/// Whether a `BITMAPINFOHEADER`'s compression code names VC-1, as Microsoft registers the codes:
/// true for `WVC1`, the Advanced profile, false for `WMV3`, the Simple or Main; None for other
/// codes.
pub(crate) fn vc1_advanced(code: [u8; 4]) -> Option<bool> {
    match &code.map(|b| b.to_ascii_uppercase()) {
        b"WVC1" => Some(true),
        b"WMV3" => Some(false),
        _ => None,
    }
}

/// VC-1 after a `BITMAPINFOHEADER`, as Matroska's `V_MS/VFW/FOURCC` carries it: for `WVC1`, the
/// sequence header in the setup data after the structure; for `WMV3`, `STRUCT_C` there and the
/// coded size in the structure (SMPTE ST 421:2013, annex J.1.3).
pub(crate) fn vc1_bitmap(private: &[u8]) -> Option<Facts> {
    vc1_format(&pieria_avi::bitmap_info(private, 0).ok()?)
}

/// The same, from the structure already read, as ASF has it too.
pub(crate) fn vc1_format(b: &pieria_avi::BitmapInfo) -> Option<Facts> {
    if vc1_advanced(b.compression)? {
        return vc1_stream(&b.extra);
    }
    let side = |s: i32| Some(s.unsigned_abs()).filter(|&s| s > 0);
    let m = match vc1::parse_struct_c(&b.extra) {
        Ok(vc1::StructC::SimpleMain(m)) => Some(m),
        _ => None,
    };
    Some(Facts {
        width: side(b.width),
        height: side(b.height),
        profile: m.map(|m| m.profile.number().into()),
        profile_name: m.map(|m| m.profile.name()),
        bit_depth: Some(8),
        chroma: Some(Chroma::Yuv420),
        // Simple and Main code progressive frames only (clause 6.1.14.4), in display order
        // unless B-frames may come (clause 5.4).
        interlaced: m.map(|_| false),
        reorder_frames: m.map(|m| u32::from(m.max_b_frames > 0)),
        ..Facts::default()
    })
}

/// VC-1's Advanced profile sequence header, wherever `data` has one: a transport stream's
/// packet, or the setup data after a `BITMAPINFOHEADER`. The size is the one pictures are
/// decoded at, as for every codec: the coded size of the entry point in effect for the first
/// frames, or the sequence's largest (SMPTE ST 421:2013, clause 6.2.13). The display size,
/// which annex I.4.3 scales pictures to for showing, isn't the size: the sample aspect ratio
/// says the shape. Samples are 8-bit 4:2:0 (clauses 5.2.1 and 6.1.14.5.3).
pub(crate) fn vc1_stream(data: &[u8]) -> Option<Facts> {
    let stream = vc1::find_stream(data).ok()??;
    let s = stream.sequence;
    let (width, height) = stream
        .entry_point
        .and_then(|e| e.coded_size)
        .unwrap_or((s.max_coded_width, s.max_coded_height));
    Some(Facts {
        width: Some(width),
        height: Some(height),
        sample_aspect_ratio: s.sample_aspect_ratio,
        frame_rate: s.frame_rate.map(|(n, d)| (u64::from(n), u64::from(d))),
        profile: Some(vc1::Profile::Advanced.number().into()),
        profile_name: Some(vc1::Profile::Advanced.name()),
        level: Some(s.level.into()),
        bit_depth: Some(8),
        chroma: Some(Chroma::Yuv420),
        colour: s.colour.map(vc1_colour),
        // Progressive segmented frames are shown as progressive (clause 6.1.13).
        interlaced: Some(s.interlace && !s.psf),
        frames_only: false,
        parameter_sets_in_stream_only: false,
        reorder_frames: None,
    })
}

/// VC-1's colour codes (tables 10 to 12) as ITU-T H.273's: the codes whose meaning is the same
/// in both pass, the rest are unspecified (2). Its matrix formulas give broadcast range.
fn vc1_colour((primaries, transfer, matrix): (u8, u8, u8)) -> Colour {
    let keep = |code: u8, same: &[u8]| if same.contains(&code) { code } else { 2 };
    Colour {
        primaries: keep(primaries, &[1, 5, 6]),
        transfer: keep(transfer, &[1, 4, 5, 6]),
        matrix: keep(matrix, &[1, 6]),
        full_range: Some(false),
    }
}

/// AV1's profile names, by its `seq_profile` (the AV1 specification, annex A).
const AV1_PROFILES: [&str; 3] = ["Main", "High", "Professional"];

/// VP9's profile names, by its `Profile`, as its specification and ffprobe name them.
const VP9_PROFILES: [&str; 4] = ["Profile 0", "Profile 1", "Profile 2", "Profile 3"];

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

/// Every profile name the functions above give: H.264's and HEVC's (annex A), AV1's, MPEG-2's
/// as observed, VC-1's and VP9's.
#[cfg(any(feature = "serde", test))]
pub(crate) const PROFILE_NAMES: [&str; 20] = [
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
    "Advanced",
    "Profile 0",
    "Profile 1",
    "Profile 2",
    "Profile 3",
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
    fn an_av1_record_without_a_sequence_header_says_so_without_a_frame() {
        // Version 1, main profile; no configuration OBUs, then only a padding OBU.
        let bare = [0x81, 0x00, 0x0C, 0x00];
        let padded = [0x81, 0x00, 0x0C, 0x00, 0x7A, 0x00];
        for record in [&bare[..], &padded[..]] {
            let facts = av1(record, None).unwrap();
            assert!(facts.parameter_sets_in_stream_only);
        }
        // Not a record: nothing to tell.
        assert_eq!(av1(&[0x01, 0, 0, 0], None), None);
    }

    /// A sequence parameter set of Main profile, level 1, 64x48, that holds `frames` alone or fields too.
    fn sequence(frames: bool) -> Vec<u8> {
        let fields = if frames { "1" } else { "00" };
        let bits = format!("11011100010001 1{fields}1001").replace(' ', "");
        let bits = format!("{bits:0<24}");
        let bytes = bits.as_bytes().chunks(8);
        let bytes = bytes.map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 2).unwrap());
        [0x67, 77, 0, 10].into_iter().chain(bytes).collect()
    }

    #[test]
    fn an_h264_stream_is_of_frames_only_where_all_its_sets_say_so() {
        let (frames, fields) = (sequence(true), sequence(false));
        let cut = &frames[..3];
        let says = |units: &[&[u8]]| h264_units(units.iter().copied()).unwrap();
        let facts = says(&[&frames]);
        assert_eq!((facts.width, facts.height), (Some(64), Some(48)));
        assert!(facts.frames_only && says(&[&frames, &frames]).frames_only);
        for units in [[&fields[..], &frames], [&frames, &fields], [&frames, cut]] {
            assert!(!says(&units).frames_only);
        }
    }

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
            .chain(VP9_PROFILES)
            .chain((0..=u8::MAX).filter_map(mpeg2::profile_name))
            .chain(
                [
                    vc1::Profile::Simple,
                    vc1::Profile::Main,
                    vc1::Profile::Advanced,
                ]
                .map(vc1::Profile::name),
            );
        for name in given {
            assert!(PROFILE_NAMES.contains(&name), "{name}");
        }
    }

    /// A `BITMAPINFOHEADER` of 320x240 with compression `code`, then `extra`.
    fn bitmap(code: &[u8; 4], extra: &[u8]) -> Vec<u8> {
        let mut b = [40u32, 320, 240].map(u32::to_le_bytes).concat();
        b.extend([1, 0, 24, 0]);
        b.extend_from_slice(code);
        b.extend([0; 20]);
        b.extend_from_slice(extra);
        b
    }

    #[test]
    fn reads_vc1_after_a_bitmap_header() {
        // STRUCT_C of the Simple profile without B-frames, as annex J.2 lays it out.
        let simple = vc1_bitmap(&bitmap(b"WMV3", &[0x0F, 0xF1, 0x00, 0x01])).unwrap();
        assert_eq!((simple.width, simple.height), (Some(320), Some(240)));
        assert_eq!(
            (simple.profile, simple.profile_name, simple.reorder_frames),
            (Some(0), Some("Simple"), Some(0))
        );
        assert_eq!(simple.interlaced, Some(false));
        // A reserved profile code: the size alone.
        let unknown = vc1_bitmap(&bitmap(b"wmv3", &[0x8F, 0xF1, 0x00, 0x01])).unwrap();
        assert_eq!((unknown.width, unknown.profile), (Some(320), None));
        assert_eq!(unknown.interlaced, None);
        // WVC1 without a sequence header, and another codec, tell nothing.
        assert_eq!(vc1_bitmap(&bitmap(b"WVC1", &[0, 0, 1, 0x0D])), None);
        assert_eq!(vc1_bitmap(&bitmap(b"H264", &[])), None);
        assert_eq!(vc1_advanced(*b"wvc1"), Some(true));
    }

    #[test]
    fn sizes_vc1_by_its_coded_size_not_its_display_size() {
        // The sequence header of `vc1-display.vc1` (`tests/files/make.sh`): coded at 176x144
        // at most, shown at 320x240 with square pixels.
        let data = [
            0, 0, 1, 0x0F, 0xCA, 0x3E, 0x05, 0x70, 0x47, 0x0A, 0x09, 0xF8, 0x1D, 0xF1, 0x80, 0x86,
            0x0A, 0x08, 0x0C, 0x80,
        ];
        let f = vc1_stream(&data).unwrap();
        assert_eq!((f.width, f.height), (Some(176), Some(144)));
        assert_eq!(f.sample_aspect_ratio, Some((1, 1)));
    }

    #[test]
    fn sizes_vc1_without_a_display_size_by_its_entry_point() {
        // A sequence of 720x576 at most, without a display extension, then an entry point
        // coding 352x288.
        let data = [
            0, 0, 1, 0x0F, 0xD3, 0xFE, 0x16, 0x71, 0x1F, 0x08, 0x80, 0, 0, 1, 0x0E, 0x4C, 0x04,
            0x2B, 0xC2, 0x3C, 0x80,
        ];
        let f = vc1_stream(&data).unwrap();
        assert_eq!((f.width, f.height), (Some(352), Some(288)));
        // Without the entry point, the sequence's largest.
        let f = vc1_stream(&data[..11]).unwrap();
        assert_eq!((f.width, f.height), (Some(720), Some(576)));
    }

    #[test]
    fn keeps_only_vc1_colour_codes_that_mean_the_same_in_h273() {
        let c = vc1_colour((1, 1, 6));
        assert_eq!((c.primaries, c.transfer, c.matrix), (1, 1, 6));
        let c = vc1_colour((5, 4, 1));
        assert_eq!((c.primaries, c.transfer, c.matrix), (5, 4, 1));
        // BT.1361's transfer (8) and reserved codes are unspecified.
        let c = vc1_colour((7, 8, 3));
        assert_eq!((c.primaries, c.transfer, c.matrix), (2, 2, 2));
        assert_eq!(c.full_range, Some(false));
    }
}
