//! Reads the configuration records in files ffmpeg's and Apple's muxers wrote (made by
//! `tests/files/make.sh`), taking them out with Pieria's own container readers, and checks every
//! field read against the parameter sets the record carries: the cross-checks
//! `docs/observations/avc-hevc-configuration-records.md` describes.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_headers::config::{parse_avc_config, parse_hevc_config};
use pieria_headers::nal::rbsp;
use pieria_headers::{h264, hevc};

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The first video track's configuration record: the `avcC` or `hvcC` atom of an MP4 or
/// QuickTime file, or a Matroska track's codec private data.
fn record(name: &str) -> Vec<u8> {
    let file = std::fs::File::open(path(name)).unwrap();
    if name.ends_with(".mkv") {
        let mkv = pieria_mkv::read(&file, &Limits::default()).unwrap();
        return mkv.tracks[0].codec_private.clone();
    }
    let movie = pieria_mp4::read(&file, &Limits::default()).unwrap();
    let entry = &movie.tracks[0].entries[0];
    entry
        .extra
        .iter()
        .find(|a| [*b"avcC", *b"hvcC"].contains(&a.kind.bytes()))
        .unwrap()
        .data
        .clone()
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
