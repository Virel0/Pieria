//! Tests on a machine with a VA-API driver. They are ignored by default, as CI has none; run them
//! on such a machine with `cargo test -p pieria-vaapi -- --ignored`, or build them with
//! `cargo test --no-run` and run the binary there with `--ignored`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_gpu::decode::Frame;
use pieria_headers::nal::annex_b;
use pieria_vaapi::{DecodeError, DeviceStatus, Status, Vaapi, capabilities};

#[test]
#[ignore = "needs a GPU with a VA-API driver"]
fn reports_a_driver_that_decodes() {
    let report = capabilities();
    assert_eq!(report.status, Status::Available);
    let started = report
        .devices
        .iter()
        .find(|d| d.status == DeviceStatus::Available)
        .unwrap();
    assert!(started.node.starts_with("renderD"));
    assert!(started.api_version.is_some());
    let decode = started
        .profiles
        .iter()
        .filter_map(|p| p.decode.as_ref())
        .next()
        .unwrap();
    assert!(!decode.formats.is_empty());
}

/// A committed test stream: the GPU crate's or this crate's.
fn test_file(name: &str) -> PathBuf {
    let own = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    if own.exists() {
        own
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-gpu/tests/files")
            .join(name)
    }
}

/// The CRC-32 of each picture the GPU decodes from `name`, in the order it puts them out.
fn decoded(vaapi: &Vaapi, name: &str) -> Result<Vec<u32>, DecodeError> {
    let limits = Limits::default();
    let data = std::fs::read(test_file(name)).unwrap();
    let mut crcs = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        crcs.push(crc32_ieee(frame.data));
        Ok(())
    };
    if name.ends_with(".h265") {
        let mut decoder = vaapi.hevc_decoder(None, &limits);
        for nal in annex_b(&data) {
            decoder.push(nal, &mut sink)?;
        }
        decoder.finish(&mut sink)?;
    } else {
        let mut decoder = vaapi.h264_decoder(None, &limits);
        for nal in annex_b(&data) {
            decoder.push(nal, &mut sink)?;
        }
        decoder.finish(&mut sink)?;
    }
    Ok(crcs)
}

/// How many of a stream's pictures are compared with ffmpeg's: all of them, except in
/// `h264-gaps-176x144`. Its `make.sh` drops pictures 4 to 6 of a stream without B-frames, so
/// the four pictures before the gap in `frame_num` come first in output order too; those after
/// it predict from frames the stream doesn't hold, which H.264 leaves undefined, and Intel's and
/// AMD's drivers decode them differently. So only those four must match; for the rest the
/// stream must decode without an error and give as many pictures as ffmpeg's decoder
/// (`docs/decisions/gpu-vaapi.md`). A hang shows as the run never finishing, so run it under a
/// time limit.
fn compared(name: &str, pictures: usize) -> usize {
    if name == "h264-gaps-176x144.h264" {
        4
    } else {
        pictures
    }
}

/// Each stream's pictures must be those ffmpeg's decoder puts out (the `make.sh` scripts), bit
/// for bit, in its order, as many as [`compared`] says, and as many in all. Every stream is
/// decoded before the test fails, naming each that differs.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.264 and H.265 Main and Main 10"]
fn decodes_every_picture_as_ffmpeg_does() {
    let vaapi = Vaapi::open().unwrap();
    let mut failed = Vec::new();
    for name in [
        "high-176x144.h264",
        "pyramid-176x144.h264",
        "mbaff-176x144.h264",
        "h264-cqm-176x144.h264",
        "h264-cavlc-176x144.h264",
        "h264-baseline-174x142.h264",
        "h264-gaps-176x144.h264",
        "hevc-open-gop-176x144.h265",
        "hevc-cut-176x144.h265",
        "hevc-slices-176x144.h265",
        "hevc-main10-176x144.h265",
        "hevc-pyramid-176x144.h265",
        "hevc-scaling-176x144.h265",
        "hevc-crop-174x142.h265",
        "hevc-escape-176x144.h265",
    ] {
        let stem = name.rsplit_once('.').unwrap().0;
        let expected: Vec<u32> = std::fs::read_to_string(test_file(&format!("{stem}.crc")))
            .unwrap()
            .lines()
            .map(|l| u32::from_str_radix(l, 16).unwrap())
            .collect();
        let compared = compared(name, expected.len());
        match decoded(&vaapi, name) {
            Ok(got) if got.len() == expected.len() && got[..compared] == expected[..compared] => {}
            Ok(got) => {
                let first = got.iter().zip(&expected).position(|(a, b)| a != b);
                failed.push(format!(
                    "{name}: {} of {} pictures, first differing {first:?}",
                    got.len(),
                    expected.len()
                ));
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Streams the VA-API path doesn't decode are refused before a driver sees them.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.264"]
fn refuses_what_the_path_does_not_decode() {
    let vaapi = Vaapi::open().unwrap();
    let data = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-headers/tests/files/h264/high444.h264"),
    )
    .unwrap();
    let mut decoder = vaapi.h264_decoder(None, &Limits::default());
    let mut sink = |_: &Frame<'_>| Ok(());
    let refused = annex_b(&data)
        .into_iter()
        .map(|nal| decoder.push(nal, &mut sink))
        .find_map(Result::err);
    assert!(matches!(refused, Some(DecodeError::Unsupported(_))));
}
