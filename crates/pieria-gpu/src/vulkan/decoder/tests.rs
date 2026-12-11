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

/// Each picture an H.264 (`.h264`) or H.265 (`.h265`) decoder on device `index` makes of
/// `name`, as it hands them on, with `process` set first.
fn pictures(
    gpu: &Gpu,
    index: usize,
    name: &str,
    process: Option<crate::picture::Process>,
) -> Result<(Vec<Picture>, Option<std::time::Duration>), DecodeError> {
    let limits = Limits::default();
    let data = std::fs::read(test_file(name)).unwrap();
    let mut out = Vec::new();
    let mut sink = |frame: &Frame<'_>| {
        out.push((frame.data.to_vec(), frame.size));
        Ok(())
    };
    let time = if name.ends_with(".h264") {
        let mut decoder = gpu.h264_decoder(Some(index), &limits);
        decoder.set_process(process)?;
        for nal in annex_b(&data) {
            decoder.push(nal, &mut sink)?;
        }
        decoder.finish(&mut sink)?;
        assert!(decoder.set_process(None).is_err() || process.is_none());
        decoder.shader_time()
    } else {
        let mut decoder = gpu.hevc_decoder(Some(index), &limits);
        decoder.set_process(process)?;
        for nal in annex_b(&data) {
            decoder.push(nal, &mut sink)?;
        }
        decoder.finish(&mut sink)?;
        assert!(decoder.set_process(None).is_err() || process.is_none());
        decoder.shader_time()
    };
    Ok((out, time))
}

/// Run on a machine whose GPU decodes H.264 or H.265 through Vulkan Video and runs compute
/// shaders, as [`decodes_every_picture_as_ffmpeg_does`] says. On every such device, each
/// picture put out through the picture shader (shrunk to an odd size; 10 bits to 8 and
/// tone-mapped, or a change of matrix) must be what the CPU's maths make of the same picture
/// decoded without it, within one code value but for one sample in 10,000, as
/// `vulkan::compute`'s tests allow for tone mapping.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264 or H.265 and runs compute shaders"]
fn processes_pictures_on_their_way_out() {
    use crate::picture::reference::{largest_difference, over_one, run};
    use crate::picture::{Colour, Filter, Light, Matrix, Process, SDR_WHITE, Transfer};
    crate::vulkan::on_gpu_thread(|| {
        let gpu = Gpu::open(&Limits::default()).unwrap();
        let tone_map = Process {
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
        let matrix = Process {
            size: Some([97, 55]),
            colour: Colour::Matrix {
                from: Matrix::Bt601,
                to: Matrix::Bt709,
            },
            ..Process::default()
        };
        let streams = [
            ("hevc-main10-176x144.h265", 10, tone_map),
            ("high-176x144.h264", 8, matrix),
        ];
        let mut runs = 0;
        for (name, depth, process) in streams {
            for index in 0..gpu.0.devices.len() {
                let Ok((expected, _)) = pictures(&gpu, index, name, None) else {
                    continue;
                };
                let (got, time) = match pictures(&gpu, index, name, Some(process)) {
                    Ok(got) => got,
                    Err(DecodeError::Unsupported(_)) => continue,
                    Err(e) => panic!("device {index}: {e}"),
                };
                runs += 1;
                assert_eq!(got.len(), expected.len());
                let settings = process.settings([176, 144], depth);
                let (mut off, mut samples) = (0, 0);
                for ((picture, size), (decoded, _)) in got.iter().zip(&expected) {
                    assert_eq!(*size, [97, 55]);
                    let want = run(&settings, decoded);
                    let worst = largest_difference(&settings.output, &want, picture);
                    assert!(worst.iter().all(|&d| d <= 16), "{name} {index}: {worst:?}");
                    off += over_one(&settings.output, &want, picture);
                    samples += picture.len();
                }
                eprintln!(
                    "{name} on device {index}: {} pictures, {off} of {samples} samples more than one off",
                    got.len()
                );
                assert!(
                    off * 10_000 <= samples,
                    "{name} {index}: {off} of {samples}"
                );
                assert!(time.is_none_or(|t| t.as_nanos() > 0));
            }
        }
        assert!(runs > 0, "no device decodes and runs the shader");
    });
}

#[test]
fn takes_new_processing_only_where_its_pictures_fit_the_readbacks() {
    use super::process::fits;
    use crate::picture::Process;
    let first = Process {
        size: Some([1280, 720]),
        ..Process::default()
    };
    // Buffers sized for the first processing of a 1920x1088 8-bit stream.
    let room = 1280 * 720 + 640 * 360 * 2;
    assert!(fits(&first, [1920, 1088], 8, room));
    let smaller = Process {
        size: Some([640, 360]),
        ..first
    };
    assert!(fits(&smaller, [1920, 1088], 8, room));
    let larger = Process {
        size: Some([1920, 1080]),
        ..first
    };
    assert!(!fits(&larger, [1920, 1088], 8, room), "a larger size");
    let deeper = Process {
        bit_depth: Some(10),
        ..first
    };
    assert!(!fits(&deeper, [1920, 1088], 8, room), "10 bits from 8");
    assert!(
        !fits(&Process::default(), [1920, 1088], 8, room),
        "the whole picture"
    );
}
