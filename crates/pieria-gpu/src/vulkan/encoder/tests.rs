use ash::vk;

use super::memory::memory_type;
use super::probe::families;
use crate::encode::{EncodeError, RateControl, Settings};

const GRAPHICS: u32 = 0x1;
const COMPUTE: u32 = 0x2;
const TRANSFER: u32 = 0x4;
const SPARSE: u32 = 0x8;
const DECODE: u32 = 0x20;
const ENCODE: u32 = 0x40;
const H264: u32 = 0x1_0000;
const H265: u32 = 0x2_0000;

#[test]
fn encodes_on_an_h264_queue_and_copies_on_a_copy_engine() {
    // NVIDIA's families: graphics, transfer-only, compute, decode, encode.
    let nvidia = [
        (GRAPHICS | COMPUTE | TRANSFER | SPARSE, 0, 16),
        (TRANSFER | SPARSE, 0, 2),
        (COMPUTE | TRANSFER | SPARSE, 0, 8),
        (DECODE | TRANSFER, 0x7, 1),
        (ENCODE | TRANSFER, H264 | H265, 1),
    ];
    assert_eq!(families(&nvidia), Some((4, 1)));
    // No transfer-only family: any other that copies.
    let shared = [(ENCODE, H264, 1), (GRAPHICS, 0, 1)];
    assert_eq!(families(&shared), Some((0, 1)));
    // Only the encode family, which copies too.
    assert_eq!(families(&[(ENCODE | TRANSFER, H264, 1)]), Some((0, 0)));
}

#[test]
fn finds_no_families_where_nothing_encodes_h264_or_copies() {
    assert_eq!(families(&[]), None);
    assert_eq!(
        families(&[(ENCODE, H265, 1), (TRANSFER, 0, 1)]),
        None,
        "H.265 only"
    );
    assert_eq!(
        families(&[(ENCODE, H264, 0), (TRANSFER, 0, 1)]),
        None,
        "no queues"
    );
    assert_eq!(families(&[(ENCODE, H264, 1)]), None, "nothing copies");
    assert_eq!(families(&[(ENCODE, H264, 1), (TRANSFER, 0, 0)]), None);
}

fn types(flags: &[vk::MemoryPropertyFlags]) -> Vec<vk::MemoryType> {
    flags
        .iter()
        .map(|&property_flags| vk::MemoryType {
            property_flags,
            heap_index: 0,
        })
        .collect()
}

#[test]
fn picks_an_allowed_memory_type_preferring_the_flags_asked() {
    use vk::MemoryPropertyFlags as F;
    let list = types(&[
        F::DEVICE_LOCAL,
        F::HOST_VISIBLE | F::HOST_COHERENT,
        F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED,
    ]);
    let host = F::HOST_VISIBLE | F::HOST_COHERENT;
    assert_eq!(
        memory_type(&list, 0b111, F::empty(), F::DEVICE_LOCAL),
        Some(0)
    );
    assert_eq!(
        memory_type(&list, 0b110, F::empty(), F::DEVICE_LOCAL),
        Some(1),
        "fallback"
    );
    assert_eq!(memory_type(&list, 0b111, host, F::HOST_CACHED), Some(2));
    assert_eq!(memory_type(&list, 0b011, host, F::HOST_CACHED), Some(1));
    assert_eq!(
        memory_type(&list, 0b001, host, F::empty()),
        None,
        "not host-visible"
    );
    assert_eq!(memory_type(&list, 0, F::empty(), F::empty()), None);
    assert_eq!(memory_type(&[], u32::MAX, F::empty(), F::empty()), None);
}

/// A picture of `settings`' size as NV12: a gradient moving with `n`, grey chroma.
fn gradient(picture: &mut [u8], settings: &Settings, n: usize) {
    let width = settings.width as usize;
    let luma = width * settings.height as usize;
    for (i, sample) in picture.iter_mut().enumerate() {
        *sample = if i < luma {
            ((i % width + i / width + 4 * n) % 256) as u8
        } else {
            128
        };
    }
}

/// Encodes 8 pictures in segments of 5, checks each segment is the parameter sets, an IDR
/// picture and P pictures, and returns the stream.
fn two_segments(rate_control: RateControl) -> Vec<u8> {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop: 5,
    };
    let gpu = crate::vulkan::shared_gpu();
    let mut encoder = gpu.h264_encoder(None, &settings).unwrap();
    let mut n = 0;
    let mut next = |picture: &mut [u8]| {
        n += 1;
        gradient(picture, &settings, n);
        Ok(n <= 8)
    };
    let mut out = Vec::new();
    let sizes: Vec<u32> = (0..3)
        .map(|_| {
            encoder
                .encode_segment(&mut next, &mut out)
                .unwrap()
                .pictures
        })
        .collect();
    assert_eq!(sizes, [5, 3, 0], "two segments, then nothing");
    let types: Vec<u8> = pieria_headers::nal::annex_b(&out)
        .iter()
        .map(|unit| unit[0] & 0x1F)
        .filter(|&t| t != 6 && t != 9)
        .collect();
    assert_eq!(types, [7, 8, 5, 1, 1, 1, 1, 7, 8, 5, 1, 1]);
    check_parameter_sets(&encoder);
    out
}

/// Checks what the driver wrote for 352x288 at 25 pictures per second: the size, uncropped as
/// it's whole macroblocks, the frame rate in the VUI's half-frame ticks, and no reordering.
fn check_parameter_sets(encoder: &crate::H264Encoder<'_>) {
    assert_eq!(encoder.plan().coded_extent, [352, 288]);
    let (sets, _) = encoder.parameter_sets();
    let sps = sets.unwrap().sps;
    assert_eq!(
        (sps.width, sps.height, sps.timing),
        (352, 288, Some((1, 50)))
    );
    assert_eq!((sps.profile_idc, sps.chroma_format_idc), (100, 1));
    assert_eq!(sps.max_num_reorder_frames, Some(0));
}

/// Needs a GPU whose Vulkan driver encodes H.264, as [`encodes_closed_segments_at_constant_qp`]
/// says. Opens an encoder and checks the parameter sets it read back, before encoding anything.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn opens_an_encoder_and_reads_back_its_parameter_sets() {
    crate::vulkan::on_gpu_thread(|| {
        let settings = Settings {
            width: 352,
            height: 288,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(30),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        let encoder = gpu.h264_encoder(None, &settings).unwrap();
        check_parameter_sets(&encoder);
    });
}

/// Needs a GPU whose Vulkan driver encodes H.264, as [`encodes_closed_segments_at_constant_qp`]
/// says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn writes_the_pixels_shape_in_the_parameter_sets() {
    crate::vulkan::on_gpu_thread(|| {
        let settings = Settings {
            width: 352,
            height: 288,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(30),
            quality_level: 0,
            sample_aspect_ratio: Some([64, 45]),
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        let encoder = gpu.h264_encoder(None, &settings).unwrap();
        let (sets, _) = encoder.parameter_sets();
        assert_eq!(sets.unwrap().sps.sample_aspect_ratio, Some((64, 45)));
    });
}

/// Needs a GPU whose Vulkan driver encodes H.264, so CI skips it. Run it on such a machine:
/// `cargo test -p pieria-gpu -- --ignored`, or build the tests for that machine with
/// `cargo test --no-run` and run the binary there with `--ignored`.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn encodes_closed_segments_at_constant_qp() {
    crate::vulkan::on_gpu_thread(|| {
        two_segments(RateControl::ConstantQp(30));
    });
}

/// Needs a GPU whose driver offers CBR, as [`encodes_closed_segments_at_constant_qp`] says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264 at a constant bitrate"]
fn encodes_closed_segments_at_a_constant_bitrate() {
    crate::vulkan::on_gpu_thread(|| {
        let out = two_segments(RateControl::Cbr(1_000_000));
        assert!(
            out.len() < 100_000,
            "about 40 kB for 8 pictures at 1 Mbit/s"
        );
    });
}

/// Needs a GPU, as [`encodes_closed_segments_at_constant_qp`] says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn refuses_a_picture_no_device_takes() {
    crate::vulkan::on_gpu_thread(|| {
        let gpu = crate::vulkan::shared_gpu();
        let settings = Settings {
            width: 16_384,
            height: 16_384,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(30),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 5,
        };
        assert!(matches!(
            gpu.h264_encoder(None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}

/// Picture `n` of a 352x288 source as NV12, with detail an encoder can't predict away: a moving
/// gradient with noise on it in luma, and chroma that changes across the picture.
fn textured(n: u32) -> Vec<u8> {
    let (w, h) = (352usize, 288usize);
    let mut state = 0x9E37_79B9u32 ^ n.wrapping_mul(0x85EB_CA6B);
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 48) as usize
    };
    let mut picture = vec![0u8; w * h * 3 / 2];
    for (i, sample) in picture.iter_mut().enumerate() {
        *sample = if i < w * h {
            ((i % w + i / w + 3 * n as usize + noise()) % 256) as u8
        } else {
            let c = i - w * h;
            ((64 + (c % w) / 3 + (c / w) * 2 + noise() / 4) % 256) as u8
        };
    }
    picture
}

/// Encodes 12 pictures of 352x288 in H.265 Main at `rate_control`, in segments of 5 (the last of
/// 2), and checks each segment is the VPS, SPS and PPS, an IDR picture and trailing pictures,
/// and the driver's SPS for Main at 8 bits. Gives the stream and its source pictures.
fn two_h265_segments(rate_control: RateControl) -> (Vec<u8>, Vec<Vec<u8>>) {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control,
        quality_level: 0,
        sample_aspect_ratio: None,
        gop: 5,
    };
    let gpu = crate::vulkan::shared_gpu();
    let mut encoder = gpu
        .encoder(crate::encode::Codec::Hevc, None, &settings)
        .unwrap();
    // What was asked of the driver, for the record (`--nocapture`).
    eprintln!(
        "tools {:?}, level {:?}, sets overridden {}",
        encoder.plan().h265,
        encoder.plan().level,
        encoder.parameter_sets().1
    );
    let mut sources = Vec::new();
    let mut next = |picture: &mut [u8]| {
        let n = sources.len() as u32;
        if n == 12 {
            return Ok(false);
        }
        picture.copy_from_slice(&textured(n));
        sources.push(picture.to_vec());
        Ok(true)
    };
    let mut out = Vec::new();
    let sizes: Vec<u32> = (0..4)
        .map(|_| {
            encoder
                .encode_segment(&mut next, &mut out)
                .unwrap()
                .pictures
        })
        .collect();
    assert_eq!(
        sizes,
        [5, 5, 2, 0],
        "two whole segments, a short one, then nothing"
    );
    let types: Vec<u8> = pieria_headers::nal::annex_b(&out)
        .iter()
        .map(|unit| (unit[0] >> 1) & 0x3f)
        .filter(|&t| !matches!(t, 35 | 39 | 40))
        .map(|t| if t == 20 { 19 } else { t })
        .collect();
    assert_eq!(
        types,
        [
            32, 33, 34, 19, 1, 1, 1, 1, 32, 33, 34, 19, 1, 1, 1, 1, 32, 33, 34, 19, 1
        ]
    );
    let sps = pieria_headers::nal::annex_b(encoder.header())
        .into_iter()
        .find(|u| (u[0] >> 1) & 0x3f == 33)
        .unwrap();
    let sps = pieria_headers::hevc::parse_sps(sps).unwrap();
    assert_eq!((sps.width, sps.height), (352, 288));
    assert_eq!((sps.bit_depth_luma, sps.profile_idc), (8, 1));
    assert!(encoder.parameter_sets().0.is_none(), "no H.264 sets");
    (out, sources)
}

/// Decodes `stream` a segment at a time, each from a decoder of its own, with the GPU's own
/// H.265 decoder, and gives each picture's SSIM (all planes) against its source in `sources`.
fn decoded_ssim(stream: &[u8], sources: &[Vec<u8>]) -> Vec<f64> {
    use crate::decode::Frame;
    use pieria_quality::{Format, Layout, Scorer, Window};
    let limits = pieria_core::Limits::default();
    let gpu = crate::vulkan::shared_gpu();
    let mut segments: Vec<Vec<&[u8]>> = Vec::new();
    for unit in pieria_headers::nal::annex_b(stream) {
        if (unit[0] >> 1) & 0x3f == 32 {
            segments.push(Vec::new());
        }
        segments.last_mut().unwrap().push(unit);
    }
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    for segment in segments {
        let mut decoder = gpu.hevc_decoder(None, &limits);
        let mut sink = |frame: &Frame<'_>| {
            assert_eq!(frame.size, [352, 288]);
            pictures.push(frame.data.to_vec());
            Ok(())
        };
        for unit in segment {
            decoder.push(unit, &mut sink).unwrap();
        }
        decoder.finish(&mut sink).unwrap();
    }
    assert_eq!(pictures.len(), sources.len(), "every picture decoded");
    let layout = Layout::new(Format::Nv12, 352, 288, &limits).unwrap();
    let mut scorer = Scorer::new(layout, Window::Gaussian).unwrap();
    let mut reference = pieria_quality::Frame::default();
    let mut decoded = pieria_quality::Frame::default();
    pictures
        .iter()
        .zip(sources)
        .map(|(picture, source)| {
            reference.unpack(&layout, source, 0, "source").unwrap();
            decoded.unpack(&layout, picture, 0, "decoded").unwrap();
            scorer.frame(&reference, &decoded).unwrap().all
        })
        .collect()
}

/// Needs a GPU whose Vulkan driver encodes and decodes H.265, as
/// [`encodes_closed_segments_at_constant_qp`] says. Each segment is decoded on its own by
/// Pieria's own Vulkan decoder and every picture compared with its source: a stream whose SPS
/// doesn't match what the driver coded (as with one NVIDIA driver at transform depth 2,
/// `docs/observations/vulkan-h265-encode.md`), or scrambled pictures, score far below.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes and decodes H.265"]
fn encodes_closed_h265_segments_that_decode_to_their_source() {
    crate::vulkan::on_gpu_thread(|| {
        for rate_control in [RateControl::ConstantQp(30), RateControl::Vbr(8_000_000)] {
            let (stream, sources) = two_h265_segments(rate_control);
            let scores = decoded_ssim(&stream, &sources);
            eprintln!(
                "{rate_control:?}: {} bytes, SSIM {scores:.3?}",
                stream.len()
            );
            if let RateControl::Vbr(rate) = rate_control {
                // 12 pictures at 25 a second: 0.48 s, 480 kB at the average (one NVIDIA driver
                // wrote 552 kB). Rate control lost, the driver falling back to a QP of its own,
                // wouldn't keep near it: at QP 30 the same pictures take 337 kB.
                let target = rate * 12 / 25 / 8;
                let bytes = stream.len() as u64;
                assert!(
                    (target * 3 / 4..=target * 13 / 10).contains(&bytes),
                    "{bytes} bytes for a target of {target}"
                );
            }
            let worst = scores.iter().copied().fold(1.0, f64::min);
            assert!(worst > 0.8, "{rate_control:?}: SSIM down to {worst:.3}");
        }
    });
}

/// Needs a Vulkan loader, as [`encodes_closed_segments_at_constant_qp`] says; Main 10 is refused
/// before any device is looked at.
#[test]
#[ignore = "needs a Vulkan loader"]
fn refuses_h265_main_10_for_now() {
    crate::vulkan::on_gpu_thread(|| {
        let settings = Settings {
            width: 352,
            height: 288,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(30),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        assert!(matches!(
            gpu.encoder(crate::encode::Codec::Hevc10, None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}

mod av1;
