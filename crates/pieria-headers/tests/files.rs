//! Reads the parameter sets in the streams `tests/files/make.sh` made with ffmpeg, and checks
//! them against what ffprobe reports for the same streams.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_headers::Colour;
use pieria_headers::h264::{H264Sps, parse_sps};
use pieria_headers::nal::annex_b;

fn sps(name: &str) -> H264Sps {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let stream = std::fs::read(path).unwrap();
    let unit = annex_b(&stream)
        .into_iter()
        .find(|u| u[0] & 0x1F == 7)
        .unwrap();
    parse_sps(unit).unwrap()
}

#[test]
fn h264_1080p_is_cropped_from_1088_lines() {
    // ffprobe: Constrained Baseline, level 40, 1920x1080, progressive, r_frame_rate 48/1
    let s = sps("h264-1080p.h264");
    assert_eq!((s.profile_idc, s.level_idc), (66, 40));
    assert!(
        s.constraint_flags & 0x40 != 0,
        "constraint set 1: Constrained Baseline"
    );
    assert_eq!((s.width, s.height, s.frames_only), (1920, 1080, true));
    assert_eq!((s.chroma_format_idc, s.bit_depth_luma), (1, 8));
    assert_eq!(s.timing, Some((1, 48)));
}

#[test]
fn h264_high_10_marked_as_hdr10() {
    // ffprobe: High 10, yuv420p10le, bt2020 primaries and matrix, smpte2084, tv range
    let s = sps("h264-hdr10.h264");
    assert_eq!(s.profile_idc, 110);
    assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 10));
    assert_eq!(
        s.colour,
        Some(Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: false
        })
    );
}

#[test]
fn h264_4_2_2_in_full_range() {
    // ffprobe: High 4:2:2, yuvj422p, pc range, no colour description
    let s = sps("h264-422.h264");
    assert_eq!((s.profile_idc, s.chroma_format_idc), (122, 2));
    assert_eq!(
        s.colour,
        Some(Colour {
            primaries: 2,
            transfer: 2,
            matrix: 2,
            full_range: true
        })
    );
}

#[test]
fn h264_interlaced_with_a_sample_aspect_ratio() {
    // ffprobe: Main, level 30, 720x480, field order tt, sar 40:33, r_frame_rate 60000/1001
    let s = sps("h264-interlaced.h264");
    assert_eq!((s.profile_idc, s.level_idc), (77, 30));
    assert_eq!((s.width, s.height, s.frames_only), (720, 480, false));
    assert_eq!(s.sample_aspect_ratio, Some((40, 33)));
    assert_eq!(s.timing, Some((1001, 60000)));
}

fn hevc_sps(name: &str) -> pieria_headers::hevc::HevcSps {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let stream = std::fs::read(path).unwrap();
    let unit = annex_b(&stream)
        .into_iter()
        .find(|u| (u[0] >> 1) & 0x3F == 33)
        .unwrap();
    pieria_headers::hevc::parse_sps(unit).unwrap()
}

#[test]
fn hevc_1080p_is_cropped_by_its_conformance_window() {
    // ffprobe: Main, level 120, 1920x1080 coded as 1920x1088, tv range
    let s = hevc_sps("hevc-1080p.h265");
    assert_eq!((s.profile_idc, s.level_idc, s.high_tier), (1, 120, false));
    assert_eq!((s.width, s.height), (1920, 1080));
    assert_eq!((s.chroma_format_idc, s.bit_depth_luma), (1, 8));
    assert_eq!(s.colour.map(|c| c.full_range), Some(false));
}

#[test]
fn hevc_main_10_marked_as_hdr10() {
    // ffprobe: Main 10, level 30, yuv420p10le, bt2020 primaries and matrix, smpte2084, tv
    let s = hevc_sps("hevc-hdr10.h265");
    assert_eq!((s.profile_idc, s.level_idc), (2, 30));
    assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 10));
    assert_eq!(
        s.colour,
        Some(Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: false
        })
    );
}

#[test]
fn hevc_4_2_2_range_extensions_with_a_sample_aspect_ratio() {
    // ffprobe: Rext (profile 4), yuv422p10le, 64x48, sar 4:3
    let s = hevc_sps("hevc-422.h265");
    assert_eq!(
        (s.profile_idc, s.chroma_format_idc, s.bit_depth_luma),
        (4, 2, 10)
    );
    assert_eq!((s.width, s.height), (64, 48));
    assert_eq!(s.sample_aspect_ratio, Some((4, 3)));
}

#[test]
fn hevc_with_temporal_sub_layers() {
    // ffprobe: Main, level 30, 64x48. The stream's sps_max_sub_layers_minus1 is 2: reading the
    // sub-layers' part of the profile correctly is what puts everything after it in place.
    let s = hevc_sps("hevc-sublayers.h265");
    assert_eq!(
        (s.profile_idc, s.level_idc, s.width, s.height),
        (1, 30, 64, 48)
    );
    assert_eq!(s.colour.map(|c| c.full_range), Some(false));
}

#[test]
fn av1_1080p_from_a_raw_obu_stream() {
    // ffprobe: Main, level 8, 1920x1080, yuv420p, tv range, no colour description
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/av1-1080p.obu");
    let stream = std::fs::read(path).unwrap();
    let s = pieria_headers::av1::find_sequence_header(&stream)
        .unwrap()
        .unwrap();
    assert_eq!((s.profile, s.level, s.tier), (0, 8, 0));
    assert_eq!((s.width, s.height, s.bit_depth), (1920, 1080, 8));
    assert_eq!(
        (s.subsampling_x, s.subsampling_y, s.monochrome),
        (true, true, false)
    );
    let unspecified = Colour {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: false,
    };
    assert_eq!(s.colour, unspecified);
    assert!(!s.still_picture && !s.reduced_still_picture_header);
}
