use std::path::PathBuf;

use pieria_bits::crc32_ieee;
use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::open;
use crate::Gpu;
use crate::decode::{Codec, DecodeError, Format, Frame};

/// Run on a machine whose GPU decodes H.264 through Vulkan Video, as below. It checks only
/// what holds on any such machine.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264"]
fn opens_a_session_for_a_1080p_stream() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = Gpu::open(&Limits::default()).unwrap();
        let format = Format {
            codec: Codec::H264,
            profile_idc: 100,
            level_idc: 40,
            bit_depth: 8,
            coded_extent: [1920, 1088],
            crop: [0, 0, 1920, 1080],
            interlaced: false,
            slots: 5,
            references: 4,
        };
        let session = open(&gpu.0, None, &format).unwrap();
        assert!(!session.name.is_empty());
        let [width, height] = session.caps.extent;
        assert!(width >= 1920 && height >= 1088);
        assert_eq!(session.dpb_views.len(), 5);
        let huge = Format {
            coded_extent: [16_384, 16_384],
            ..format
        };
        assert!(matches!(
            open(&gpu.0, None, &huge),
            Err(DecodeError::Unsupported(_))
        ));
        assert!(matches!(
            open(&gpu.0, Some(1_000), &format),
            Err(DecodeError::Unsupported(_))
        ));
    });
}

fn test_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The CRC-32 of each picture the GPU decodes from `name`, in the order it puts them out.
fn decoded(name: &str) -> Result<Vec<u32>, DecodeError> {
    let limits = Limits::default();
    let gpu = Gpu::open(&limits).unwrap();
    let mut decoder = gpu.h264_decoder(None, &limits);
    let data = std::fs::read(test_file(&format!("{name}.h264"))).unwrap();
    let mut crcs = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        assert_eq!(frame.data.len(), 176 * 144 * 3 / 2);
        crcs.push(crc32_ieee(frame.data));
        Ok(())
    };
    for nal in annex_b(&data) {
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    Ok(crcs)
}

/// Run on a machine whose GPU decodes H.264 through Vulkan Video, with
/// `cargo test -p pieria-gpu -- --ignored`, or build the tests for that machine with
/// `cargo test --no-run` and run the binary there with `--ignored`. Each stream's pictures must
/// be those ffmpeg's decoder puts out (`tests/files/make.sh`), bit for bit, in its order.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264"]
fn decodes_every_picture_as_ffmpeg_does() {
    crate::vulkan::on_gpu_thread(|| {
        for name in ["high-176x144", "pyramid-176x144", "mbaff-176x144"] {
            let expected: Vec<u32> = std::fs::read_to_string(test_file(&format!("{name}.crc")))
                .unwrap()
                .lines()
                .map(|line| u32::from_str_radix(line, 16).unwrap())
                .collect();
            assert_eq!(decoded(name).unwrap(), expected, "{name}");
        }
    });
}

/// The CRC-32 of each picture the GPU decodes from the H.265 stream `name`, in the order it
/// puts them out, each `bytes` long.
fn decoded_hevc(name: &str, bytes: usize) -> Result<Vec<u32>, DecodeError> {
    let limits = Limits::default();
    let gpu = Gpu::open(&limits).unwrap();
    let mut decoder = gpu.hevc_decoder(None, &limits);
    let data = std::fs::read(test_file(&format!("{name}.h265"))).unwrap();
    let mut crcs = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        assert_eq!(frame.data.len(), bytes);
        crcs.push(crc32_ieee(frame.data));
        Ok(())
    };
    for nal in annex_b(&data) {
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    Ok(crcs)
}

/// As [`decodes_every_picture_as_ffmpeg_does`], for H.265: Main streams as NV12 and Main 10 as
/// P010, each picture as ffmpeg's decoder puts it out (`tests/files/make.sh`).
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn decodes_every_hevc_picture_as_ffmpeg_does() {
    crate::vulkan::on_gpu_thread(|| {
        let nv12 = 176 * 144 * 3 / 2;
        for (name, bytes) in [
            ("hevc-open-gop-176x144", nv12),
            ("hevc-slices-176x144", nv12),
            ("hevc-scaling-176x144", nv12),
            ("hevc-pyramid-176x144", nv12),
            ("hevc-cut-176x144", nv12),
            ("hevc-main10-176x144", nv12 * 2),
        ] {
            let expected: Vec<u32> = std::fs::read_to_string(test_file(&format!("{name}.crc")))
                .unwrap()
                .lines()
                .map(|line| u32::from_str_radix(line, 16).unwrap())
                .collect();
            assert_eq!(decoded_hevc(name, bytes).unwrap(), expected, "{name}");
        }
    });
}

/// The CRC-32 of each frame the GPU decodes from the AV1 stream `name`, in the order it puts
/// them out, each `bytes` long.
fn decoded_av1(name: &str, bytes: usize) -> Result<Vec<u32>, DecodeError> {
    let limits = Limits::default();
    let gpu = Gpu::open(&limits).unwrap();
    let mut decoder = gpu.av1_decoder(None, &limits);
    let data = std::fs::read(test_file(&format!("{name}.obu"))).unwrap();
    let mut crcs = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        assert_eq!(frame.data.len(), bytes);
        crcs.push(crc32_ieee(frame.data));
        Ok(())
    };
    for unit in pieria_headers::av1::temporal_units(&data, &limits).unwrap() {
        decoder.push(unit, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    Ok(crcs)
}

/// As [`decodes_every_picture_as_ffmpeg_does`], for AV1: 8-bit streams as NV12 and 10-bit ones
/// as P010, each frame as ffmpeg's libdav1d decoder puts it out without film grain
/// (`tests/files/make.sh`).
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes AV1"]
fn decodes_every_av1_frame_as_ffmpeg_does() {
    crate::vulkan::on_gpu_thread(|| {
        let small = 256 * 144 * 3 / 2;
        for (name, bytes) in [
            ("av1-access-256x144", small),
            ("av1-cut-256x144", small),
            ("av1-grain10-256x144", small * 2),
            ("av1-superres-256x144", small),
            ("av1-tiles-512x256", 512 * 256 * 3 / 2),
        ] {
            let expected: Vec<u32> = std::fs::read_to_string(test_file(&format!("{name}.crc")))
                .unwrap()
                .lines()
                .map(|line| u32::from_str_radix(line, 16).unwrap())
                .collect();
            assert_eq!(decoded_av1(name, bytes).unwrap(), expected, "{name}");
        }
    });
}

/// A picture handed on: its bytes and size.
type Picture = (Vec<u8>, [u32; 2]);

/// Each picture `decoder` makes of `name`'s NAL units, as it hands them on.
fn pictures(decoder: &mut crate::HevcDecoder<'_>, name: &str) -> Result<Vec<Picture>, DecodeError> {
    let data = std::fs::read(test_file(&format!("{name}.h265"))).unwrap();
    let mut out = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        out.push((frame.data.to_vec(), frame.size));
        Ok(())
    };
    for nal in annex_b(&data) {
        decoder.push(nal, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    Ok(out)
}

/// Run on a machine whose GPU decodes H.265 through Vulkan Video and runs compute shaders, as
/// [`decodes_every_picture_as_ffmpeg_does`] says. On every such device, each picture put out
/// through the picture shader (shrunk to an odd size, 10 bits to 8, tone-mapped) must be what
/// the CPU's maths make of the same picture decoded without it, within one code value.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn processes_pictures_on_their_way_out() {
    use crate::picture::reference::{largest_difference, run};
    use crate::picture::{Colour, Filter, Light, Process, SDR_WHITE, Transfer};
    crate::vulkan::on_gpu_thread(|| {
        let limits = Limits::default();
        let gpu = Gpu::open(&limits).unwrap();
        let process = Process {
            size: Some([97, 55]),
            bit_depth: Some(8),
            filter: Filter::Bicubic,
            colour: Colour::ToneMap {
                transfer: Transfer::Pq,
                light: Light::default(),
                target: SDR_WHITE,
            },
            ..Process::default()
        };
        let mut devices = 0;
        for index in 0..gpu.0.devices.len() {
            let mut plain = gpu.hevc_decoder(Some(index), &limits);
            let Ok(expected) = pictures(&mut plain, "hevc-main10-176x144") else {
                continue;
            };
            let mut processed = gpu.hevc_decoder(Some(index), &limits);
            processed.set_process(Some(process)).unwrap();
            let got = match pictures(&mut processed, "hevc-main10-176x144") {
                Ok(got) => got,
                Err(DecodeError::Unsupported(_)) => continue,
                Err(e) => panic!("device {index}: {e}"),
            };
            devices += 1;
            assert_eq!(got.len(), expected.len());
            let settings = process.settings([176, 144], 10);
            for ((picture, size), (decoded, _)) in got.iter().zip(&expected) {
                assert_eq!(*size, [97, 55]);
                let want = run(&settings, decoded);
                let worst = largest_difference(&settings.output, &want, picture);
                assert!(worst.iter().all(|&d| d <= 1), "device {index}: {worst:?}");
            }
            assert!(processed.shader_time().is_none_or(|t| t.as_nanos() > 0));
            assert!(processed.set_process(None).is_err(), "can't be turned off");
        }
        assert!(devices > 0, "no device decodes H.265 and runs the shader");
    });
}
