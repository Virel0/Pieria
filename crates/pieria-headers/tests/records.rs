//! Reads the configuration records in files ffmpeg's and Apple's muxers wrote (made by
//! `tests/files/make.sh`), taking them out with Pieria's own container readers. H.264's and HEVC's
//! are checked field by field against the parameter sets they carry: the cross-checks
//! `docs/observations/avc-hevc-configuration-records.md` describes. AV1's are checked against the
//! sequence header they carry, and AV1's and Dolby Vision's against what ffprobe reports.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::av1::{Av1Config, find_sequence_header, parse_av1_config};
use pieria_headers::config::{parse_avc_config, parse_hevc_config, write_hevc_config};
use pieria_headers::dolby_vision::{DolbyVisionConfig, parse_config};
use pieria_headers::nal::rbsp;
use pieria_headers::{Colour, h264, hevc};

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The first video track's configuration record: the `avcC`, `hvcC` or `av1C` atom of an MP4 or
/// QuickTime file, or a Matroska track's codec private data.
fn record(name: &str) -> Vec<u8> {
    if name.ends_with(".mkv") {
        let file = std::fs::File::open(path(name)).unwrap();
        let mkv = pieria_mkv::read(&file, &Limits::default()).unwrap();
        return mkv.tracks[0].codec_private.clone();
    }
    [b"avcC", b"hvcC", b"av1C"]
        .into_iter()
        .find_map(|kind| atom(name, *kind))
        .unwrap()
}

/// The atom of `kind` in the first video track's sample entry of an MP4 or QuickTime file.
fn atom(name: &str, kind: [u8; 4]) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path(name)).unwrap();
    let movie = pieria_mp4::read(&file, &Limits::default()).unwrap();
    let entry = &movie.tracks[0].entries[0];
    let found = entry.extra.iter().find(|a| a.kind.bytes() == kind)?;
    Some(found.data.clone())
}

/// Checks an H.264 record against its own SPS, returning the SPS.
fn avc(name: &str) -> (pieria_headers::config::AvcConfig, h264::H264Sps) {
    let c = parse_avc_config(&record(name)).unwrap();
    let sps_nal = &c.sps[0];
    // Bytes 1-3 of the record are the three after the SPS's NAL header.
    assert_eq!(
        [c.profile_idc, c.constraint_flags, c.level_idc],
        sps_nal[1..4],
        "{name}"
    );
    assert_eq!(c.nal_length_size, 4, "{name}");
    assert_eq!(c.pps[0][0] & 0x1F, 8, "{name}: a picture parameter set");
    let sps = h264::parse_sps(sps_nal).unwrap();
    (c, sps)
}

#[test]
fn h264_records_from_ffmpeg_and_apple_agree_with_their_parameter_sets() {
    let (c, sps) = avc("avc-baseline.mp4");
    assert_eq!(
        (sps.profile_idc, c.chroma_and_depths),
        (66, None),
        "Baseline adds no fields"
    );

    for name in ["avc-high10.mp4", "avc-high422.mkv", "avc-apple.mov"] {
        let (c, sps) = avc(name);
        let (chroma, luma, chroma_depth) = c.chroma_and_depths.unwrap();
        assert_eq!(u32::from(chroma), sps.chroma_format_idc, "{name}");
        assert_eq!(u32::from(luma), sps.bit_depth_luma, "{name}");
        assert_eq!(u32::from(chroma_depth), sps.bit_depth_chroma, "{name}");
    }
    let (c, _) = avc("avc-high422.mkv");
    assert_eq!(c.chroma_and_depths, Some((2, 8, 8)));
    let (c, _) = avc("avc-high10.mp4");
    assert_eq!(c.chroma_and_depths, Some((1, 10, 10)));
}

/// Checks an HEVC record against its own SPS, returning both.
fn hevc_checked(name: &str) -> (pieria_headers::config::HevcConfig, hevc::HevcSps) {
    let c = parse_hevc_config(&record(name)).unwrap();
    let sps_nal = c.units(33).next().unwrap();
    // The general profile, tier and level: 12 bytes after the SPS's 2-byte header and its
    // first byte, once emulation prevention is out.
    let payload = rbsp(&sps_nal[2..]);
    assert_eq!(c.profile_tier_level, payload[1..13], "{name}");
    // The sub-layer count: sps_max_sub_layers_minus1, plus 1.
    assert_eq!(c.temporal_layers, ((payload[0] >> 1) & 0x07) + 1, "{name}");
    assert_eq!(c.nal_length_size, 4, "{name}");
    for array in &c.arrays {
        for unit in &array.units {
            assert_eq!(
                (unit[0] >> 1) & 0x3F,
                array.nal_type,
                "{name}: each unit is its array's type"
            );
        }
    }
    let sps = hevc::parse_sps(sps_nal).unwrap();
    assert_eq!(
        u32::from(c.chroma_format_idc),
        sps.chroma_format_idc,
        "{name}"
    );
    assert_eq!(u32::from(c.bit_depth_luma), sps.bit_depth_luma, "{name}");
    assert_eq!(
        u32::from(c.bit_depth_chroma),
        sps.bit_depth_chroma,
        "{name}"
    );
    (c, sps)
}

#[test]
fn hevc_records_from_ffmpeg_and_apple_agree_with_their_parameter_sets() {
    let (c, _) = hevc_checked("hevc-sublayers.mp4");
    assert_eq!(c.temporal_layers, 3);
    assert!(
        c.units(32).next().is_some() && c.units(34).next().is_some(),
        "VPS and PPS too"
    );
    assert!(
        c.arrays.iter().filter(|a| a.nal_type != 39).all(|a| a.flag),
        "MP4: set for parameter sets"
    );

    let (c, sps) = hevc_checked("hevc-444.mkv");
    assert_eq!((c.chroma_format_idc, sps.chroma_format_idc), (3, 3));
    assert!(c.arrays.iter().all(|a| !a.flag), "Matroska: clear");

    let (c, sps) = hevc_checked("hevc-apple.mov");
    assert_eq!((c.temporal_layers, sps.bit_depth_luma), (1, 10));
}

/// The record `write_hevc_config` writes from the first video, sequence and picture parameter
/// sets of the record in `name`.
fn rewritten(name: &str) -> (Vec<u8>, Vec<u8>) {
    let written = record(name);
    let c = parse_hevc_config(&written).unwrap();
    let first = |t: u8| c.units(t).next().unwrap();
    let ours = write_hevc_config(first(32), first(33), first(34), &Limits::default()).unwrap();
    (ours, written)
}

#[test]
fn hevc_records_written_from_parameter_sets_equal_ffmpegs() {
    // Three temporal sub-layers, not nested; then a minimum spatial segmentation of 37 with
    // each kind of parallelism the picture parameter set allows, which byte 15 names.
    for (name, parallelism) in [
        ("hevc-sublayers.mp4", 0),
        ("hevc-segmentation-slices.mp4", 1),
        ("hevc-segmentation-tiles.mp4", 2),
        ("hevc-segmentation-wavefronts.mp4", 3),
        ("hevc-segmentation-tiles-wavefronts.mp4", 0),
    ] {
        let (ours, ffmpeg) = rewritten(name);
        assert_eq!(ours, ffmpeg, "{name}");
        assert_eq!(ffmpeg[15], 0xFC | parallelism, "{name}");
        if name != "hevc-sublayers.mp4" {
            assert_eq!(ffmpeg[13..15], [0xF0, 37], "{name}: the segmentation");
        }
    }
    // Apple's muxer leaves the nesting bit clear where the sequence parameter set sets it, and
    // ffmpeg's follows the set: that is the only difference.
    let (ours, apple) = rewritten("hevc-apple.mov");
    assert_eq!(ours.len(), apple.len());
    let differ: Vec<usize> = (0..ours.len()).filter(|&i| ours[i] != apple[i]).collect();
    assert_eq!(differ, [21]);
    assert_eq!((ours[21], apple[21]), (0x0F, 0x0B));
}

#[test]
fn refuses_to_write_an_hevc_record_from_sets_that_dont_read() {
    let (_, ffmpeg) = rewritten("hevc-sublayers.mp4");
    let c = parse_hevc_config(&ffmpeg).unwrap();
    let first = |t: u8| c.units(t).next().unwrap();
    let limits = Limits::default();
    // The sets in the wrong places, a sequence parameter set cut short, and a set too long for
    // its 16-bit length.
    assert!(write_hevc_config(first(33), first(33), first(34), &limits).is_err());
    assert!(write_hevc_config(first(32), &first(33)[..8], first(34), &limits).is_err());
    assert!(write_hevc_config(first(32), first(33), first(33), &limits).is_err());
    let mut long = first(34).to_vec();
    long.resize(70_000, 0x55);
    assert!(write_hevc_config(first(32), first(33), &long, &limits).is_err());
}

/// Checks an AV1 record against the sequence header in its configuration OBUs, returning both.
fn av1_checked(name: &str) -> (Av1Config, pieria_headers::av1::Av1SequenceHeader) {
    let c = parse_av1_config(&record(name)).unwrap();
    let s = find_sequence_header(&c.config_obus).unwrap().unwrap();
    assert_eq!(
        (c.profile, c.level, c.tier),
        (s.profile, s.level, s.tier),
        "{name}"
    );
    assert_eq!(c.high_bitdepth, s.bit_depth > 8, "{name}");
    assert_eq!(c.twelve_bit, s.bit_depth == 12, "{name}");
    assert_eq!(c.monochrome, s.monochrome, "{name}");
    assert_eq!(
        (c.subsampling_x, c.subsampling_y, c.chroma_sample_position),
        (s.subsampling_x, s.subsampling_y, s.chroma_sample_position),
        "{name}"
    );
    (c, s)
}

#[test]
fn av1_records_agree_with_their_sequence_headers_and_ffprobe() {
    // ffprobe: Main, level 0, 128x96, yuv420p10le, bt2020 primaries and matrix, smpte2084, tv
    let (_, s) = av1_checked("av1-hdr10.mp4");
    assert_eq!((s.width, s.height, s.bit_depth, s.level), (128, 96, 10, 0));
    let hdr10 = Colour {
        primaries: 9,
        transfer: 16,
        matrix: 9,
        full_range: false,
    };
    assert_eq!(s.colour, hdr10);

    // ffprobe: Main, yuv420p, bt709 throughout, pc range
    let (_, s) = av1_checked("av1-full-range.mkv");
    assert_eq!(
        (s.bit_depth, s.subsampling_x, s.subsampling_y),
        (8, true, true)
    );
    let bt709 = Colour {
        primaries: 1,
        transfer: 1,
        matrix: 1,
        full_range: true,
    };
    assert_eq!(s.colour, bt709);

    // ffprobe: Main, yuv420p10le, bt2020 primaries and matrix, arib-std-b67 (HLG), tv
    let (_, s) = av1_checked("dv-av1.mp4");
    assert_eq!(
        (s.bit_depth, s.colour.transfer, s.colour.full_range),
        (10, 18, false)
    );
}

/// ffprobe's DOVI configuration record for every Dolby Vision file: version 1.0, level 1, an RPU
/// and a base layer, compatibility ID 4, no metadata compression.
fn assert_8_4_like(c: DolbyVisionConfig, profile: u8) {
    let expected = DolbyVisionConfig {
        version_major: 1,
        version_minor: 0,
        profile,
        level: 1,
        rpu_present: true,
        el_present: false,
        bl_present: true,
        bl_signal_compatibility_id: 4,
        md_compression: 0,
    };
    assert_eq!(c, expected);
}

#[test]
fn dolby_vision_records_from_apple_and_ffmpeg_agree_with_ffprobe() {
    // Apple's muxer: an hvc1 entry with a dvvC box beside its hvcC.
    let apple = atom("dv-apple.mov", *b"dvvC").unwrap();
    assert_eq!(apple.len(), 24, "the record's full size");
    assert_8_4_like(parse_config(&apple).unwrap(), 8);

    // ffmpeg with SVT-AV1: an av01 entry with a dvvC box beside its av1C, for profile 10.
    assert_8_4_like(
        parse_config(&atom("dv-av1.mp4", *b"dvvC").unwrap()).unwrap(),
        10,
    );

    // ffmpeg's Matroska muxer: a block addition mapping typed with the box's name.
    let file = std::fs::File::open(path("dv-hevc.mkv")).unwrap();
    let mkv = pieria_mkv::read(&file, &Limits::default()).unwrap();
    let mapping = mkv.tracks[0]
        .block_additions
        .iter()
        .find(|a| a.id_type == u64::from(u32::from_be_bytes(*b"dvvC")))
        .unwrap();
    assert_eq!(mapping.extra_data, apple, "the same record Apple wrote");
}
