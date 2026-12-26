//! Tests on a machine with a VA-API driver. They are ignored by default, as CI has none; run them
//! on such a machine with `cargo test -p pieria-vaapi -- --ignored`, or build them with
//! `cargo test --no-run` and run the binary there with `--ignored`. The encoding tests need a
//! driver that encodes H.264 at constant QP.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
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
        "hevc-rows-176x136.h265",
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

#[path = "gpu/mpeg2.rs"]
mod mpeg2;

mod encode {
    use pieria_core::Limits;
    use pieria_gpu::encode::{RateControl, Settings};
    use pieria_headers::h264::{parse_picture, parse_sequence, parse_slice_header};
    use pieria_headers::nal::annex_b;
    use pieria_vaapi::encode::{self, Codec, Encoder, Headers};

    const WIDTH: u32 = 320;
    const HEIGHT: u32 = 180;

    /// A picture that moves: a diagonal ramp shifted by `index` samples, chroma ramps beside it.
    fn picture(index: u32, out: &mut [u8]) {
        let luma = (WIDTH * HEIGHT) as usize;
        let (y, c) = out.split_at_mut(luma);
        for (i, v) in y.iter_mut().enumerate() {
            let (x, row) = (i as u32 % WIDTH, i as u32 / WIDTH);
            *v = ((x + row + 3 * index) % 220 + 16) as u8;
        }
        for (i, v) in c.iter_mut().enumerate() {
            *v = ((i as u32 / 2 + index) % 200 + 28) as u8;
        }
    }

    fn settings() -> Settings {
        Settings {
            width: WIDTH,
            height: HEIGHT,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(28),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 20,
        }
    }

    /// Encodes 50 pictures, a segment at a time, and returns each segment.
    fn segments(encoder: &mut Encoder) -> Vec<Vec<u8>> {
        let mut index = 0;
        let mut next = |out: &mut [u8]| {
            if index == 50 {
                return Ok(false);
            }
            picture(index, out);
            index += 1;
            Ok(true)
        };
        let mut all = Vec::new();
        loop {
            let mut segment = Vec::new();
            let stats = encoder.encode_segment(&mut next, &mut segment).unwrap();
            if stats.pictures == 0 {
                return all;
            }
            assert_eq!(stats.bytes, segment.len() as u64);
            all.push(segment);
        }
    }

    /// Checks that each segment starts with the parameter sets and an IDR picture, and that its
    /// pictures count on from there, parsing every header back.
    fn check(segments: &[Vec<u8>]) {
        let limits = Limits::default();
        assert_eq!(segments.len(), 3);
        for (number, segment) in segments.iter().enumerate() {
            let units = annex_b(segment);
            let [sps_unit, pps_unit, slices @ ..] = units.as_slice() else {
                panic!("a segment without its parameter sets")
            };
            assert_eq!((sps_unit[0] & 0x1f, pps_unit[0] & 0x1f), (7, 8));
            let sps = parse_sequence(sps_unit, &limits).unwrap();
            assert_eq!(
                (sps.profile_idc, sps.cropped_size()),
                (100, (WIDTH, HEIGHT))
            );
            let pps = parse_picture(pps_unit, &sps, &limits).unwrap();
            let slices: Vec<_> = slices
                .iter()
                .filter(|u| matches!(u[0] & 0x1f, 1 | 5))
                .map(|u| parse_slice_header(u, &sps, &pps, &limits).unwrap())
                .collect();
            assert_eq!(slices.len(), if number == 2 { 10 } else { 20 });
            for (position, slice) in slices.iter().enumerate() {
                assert_eq!(slice.idr, position == 0);
                assert_eq!(slice.slice_type % 5, if position == 0 { 2 } else { 0 });
                assert_eq!(slice.frame_num, position as u32);
                assert_eq!(slice.pic_order_cnt_lsb, 2 * position as u32);
                if position == 0 {
                    assert_eq!(usize::from(slice.idr_pic_id), number);
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU whose VA-API driver encodes H.264"]
    fn encodes_h264_segments_with_pieria_s_headers() {
        let mut encoder = encode::open(Codec::H264, None, &settings(), &Limits::default()).unwrap();
        assert_eq!(encoder.plan().headers, Headers::Pieria);
        let segments = segments(&mut encoder);
        check(&segments);
        let sets = encoder.parameter_sets();
        assert!(segments.iter().all(|s| s.starts_with(sets)));
    }

    #[test]
    #[ignore = "needs a GPU whose VA-API driver encodes H.264"]
    fn encodes_h264_segments_with_the_driver_s_headers() {
        let mut encoder =
            encode::open_with_driver_headers(Codec::H264, None, &settings(), &Limits::default())
                .unwrap();
        assert_eq!(encoder.plan().headers, Headers::Driver);
        check(&segments(&mut encoder));
    }
}

mod encode_hevc {
    use pieria_core::Limits;
    use pieria_gpu::encode::{RateControl, Settings};
    use pieria_headers::hevc::{SliceType, parse_picture, parse_sequence, parse_slice_header};
    use pieria_headers::nal::annex_b;
    use pieria_vaapi::Vaapi;
    use pieria_vaapi::encode::{self, Codec};

    const WIDTH: u32 = 320;
    const HEIGHT: u32 = 180;

    /// A moving ramp, as NV12, or as P010 (each 10-bit sample in the high bits of two bytes).
    fn picture(index: u32, ten_bit: bool, out: &mut [u8]) {
        let samples = (WIDTH * HEIGHT * 3 / 2) as usize;
        for i in 0..samples {
            let (x, row) = (i as u32 % WIDTH, i as u32 / WIDTH);
            let v = ((x + row + 3 * index) % 220 + 16) as u16;
            if ten_bit {
                let [lo, hi] = ((v << 2) << 6).to_le_bytes();
                out[2 * i] = lo;
                out[2 * i + 1] = hi;
            } else {
                out[i] = v as u8;
            }
        }
    }

    /// The luma PSNR, in dB, of `segment` decoded by Pieria's VA-API decoder against pictures
    /// `first` on of [`picture`]; it also checks that every picture comes out, in order.
    fn decoded_psnr(segment: &[u8], first: u32, count: usize, ten_bit: bool) -> f64 {
        let vaapi = Vaapi::open().unwrap();
        let mut decoder = vaapi.hevc_decoder(None, &Limits::default());
        let luma = (WIDTH * HEIGHT) as usize;
        let bytes = if ten_bit { 2 } else { 1 };
        let mut source = vec![0; luma * 3 / 2 * bytes];
        let (mut squared, mut pictures) = (0.0, 0);
        let mut sink = |frame: &pieria_gpu::decode::Frame<'_>| {
            assert_eq!(frame.size, [WIDTH, HEIGHT]);
            assert_eq!(frame.order, pictures as i32);
            picture(first + pictures, ten_bit, &mut source);
            let sample = |data: &[u8], i: usize| {
                if ten_bit {
                    f64::from(u16::from_le_bytes([data[2 * i], data[2 * i + 1]]) >> 8)
                } else {
                    f64::from(data[i])
                }
            };
            for i in 0..luma {
                let d = sample(frame.data, i) - sample(&source, i);
                squared += d * d;
            }
            pictures += 1;
            Ok(())
        };
        for nal in annex_b(segment) {
            decoder.push(nal, &mut sink).unwrap();
        }
        decoder.finish(&mut sink).unwrap();
        assert_eq!(pictures as usize, count);
        let mse = squared / (luma * count) as f64;
        10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
    }

    /// Encodes 50 pictures in segments of 20 and checks each segment: a VPS, SPS and PPS, an IDR
    /// picture, then inter pictures counting on (low-delay B pictures where the driver wants both
    /// lists filled, else P), every header parsed back, and Pieria's decoder decoding them all
    /// close to the source.
    fn encodes(codec: Codec) {
        let settings = Settings {
            width: WIDTH,
            height: HEIGHT,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(30),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 20,
        };
        let limits = Limits::default();
        let mut encoder = encode::open(codec, None, &settings, &limits).unwrap();
        let ten_bit = codec == Codec::Hevc10;
        let mut index = 0;
        let mut next = |out: &mut [u8]| {
            if index == 50 {
                return Ok(false);
            }
            picture(index, ten_bit, out);
            index += 1;
            Ok(true)
        };
        for number in 0..3 {
            let mut segment = Vec::new();
            encoder.encode_segment(&mut next, &mut segment).unwrap();
            let units = annex_b(&segment);
            let types: Vec<u8> = units.iter().map(|u| (u[0] >> 1) & 0x3f).collect();
            assert_eq!(types[..3], [32, 33, 34]);
            let sps = parse_sequence(units[1], &limits).unwrap();
            assert_eq!(sps.cropped_size(), (WIDTH, HEIGHT));
            assert_eq!(sps.bit_depth_luma_minus8, if ten_bit { 2 } else { 0 });
            let pps = parse_picture(units[2], &sps).unwrap();
            let slices: Vec<_> = units[3..]
                .iter()
                .filter(|u| (u[0] >> 1) & 0x3f < 32)
                .map(|u| parse_slice_header(u, &sps, &pps, None, &limits).unwrap())
                .collect();
            assert_eq!(slices.len(), if number == 2 { 10 } else { 20 });
            let inter = if encoder.plan().low_delay_b {
                SliceType::B
            } else {
                SliceType::P
            };
            for (position, slice) in slices.iter().enumerate() {
                let expected = if position == 0 { SliceType::I } else { inter };
                assert_eq!(slice.slice_type, expected);
                assert_eq!(slice.slice_pic_order_cnt_lsb, position as u32);
                assert_eq!(slice.num_ref_idx_l1_active_minus1, 0);
            }
            let psnr = decoded_psnr(&segment, number * 20, slices.len(), ten_bit);
            assert!(psnr > 35.0, "segment {number}: {psnr:.2} dB");
        }
    }

    #[test]
    #[ignore = "needs a GPU whose VA-API driver encodes H.265 Main"]
    fn encodes_hevc_main_segments() {
        encodes(Codec::Hevc);
    }

    #[test]
    #[ignore = "needs a GPU whose VA-API driver encodes H.265 Main 10"]
    fn encodes_hevc_main_10_segments() {
        encodes(Codec::Hevc10);
    }
}
