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
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        let encoder = gpu.h264_encoder(None, &settings).unwrap();
        check_parameter_sets(&encoder);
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
            gop: 5,
        };
        assert!(matches!(
            gpu.h264_encoder(None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}

/// Encodes 8 pictures of 352x288 in `codec` in segments of 5, checks each segment is the VPS,
/// SPS and PPS, an IDR picture and trailing pictures, and that the driver's SPS is for the
/// codec's profile and depth, and returns the stream.
fn two_h265_segments(codec: crate::encode::Codec, rate_control: RateControl) -> Vec<u8> {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control,
        quality_level: 0,
        gop: 5,
    };
    let gpu = crate::vulkan::shared_gpu();
    let mut encoder = gpu.encoder(codec, None, &settings).unwrap();
    // What was asked of the driver, for the record (`--nocapture`).
    eprintln!(
        "{codec:?}: tools {:?}, level {:?}, sets overridden {}",
        encoder.plan().h265,
        encoder.plan().level,
        encoder.parameter_sets().1
    );
    let ten_bit = codec.ten_bit();
    let mut n = 0;
    let mut nv12 = vec![0u8; 352 * 288 * 3 / 2];
    let mut next = |picture: &mut [u8]| {
        n += 1;
        gradient(&mut nv12, &settings, n);
        if ten_bit {
            for (out, &v) in picture.as_chunks_mut::<2>().0.iter_mut().zip(&nv12) {
                *out = (u16::from(v) << 8).to_le_bytes();
            }
        } else {
            picture.copy_from_slice(&nv12);
        }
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
        .map(|unit| (unit[0] >> 1) & 0x3f)
        .filter(|&t| !matches!(t, 35 | 39 | 40))
        .map(|t| if t == 20 { 19 } else { t })
        .collect();
    assert_eq!(types, [32, 33, 34, 19, 1, 1, 1, 1, 32, 33, 34, 19, 1, 1]);
    let sps = pieria_headers::nal::annex_b(encoder.header())
        .into_iter()
        .find(|u| (u[0] >> 1) & 0x3f == 33)
        .unwrap();
    let sps = pieria_headers::hevc::parse_sps(sps).unwrap();
    let depth = if ten_bit { 10 } else { 8 };
    assert_eq!((sps.width, sps.height), (352, 288));
    assert_eq!(
        (sps.bit_depth_luma, sps.profile_idc),
        (depth, u8::from(ten_bit) + 1)
    );
    assert!(encoder.parameter_sets().0.is_none(), "no H.264 sets");
    out
}

/// Needs a GPU whose Vulkan driver encodes H.265, as [`encodes_closed_segments_at_constant_qp`]
/// says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.265"]
fn encodes_closed_h265_segments_in_main() {
    use crate::encode::Codec;
    crate::vulkan::on_gpu_thread(|| {
        two_h265_segments(Codec::Hevc, RateControl::ConstantQp(30));
        let out = two_h265_segments(Codec::Hevc, RateControl::Vbr(1_000_000));
        assert!(
            out.len() < 100_000,
            "about 40 kB for 8 pictures at 1 Mbit/s"
        );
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
            gop: 5,
        };
        let gpu = crate::vulkan::shared_gpu();
        assert!(matches!(
            gpu.encoder(crate::encode::Codec::Hevc10, None, &settings),
            Err(EncodeError::Unsupported(_))
        ));
    });
}
