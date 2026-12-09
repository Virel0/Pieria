use ash::vk;
use pieria_core::Limits;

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

/// Needs a GPU whose Vulkan driver encodes H.264, so CI skips it. Run it on such a machine:
/// `cargo test -p pieria-gpu -- --ignored`, or build the tests for that machine with
/// `cargo test --no-run` and run the binary there with `--ignored`.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn opens_an_encoder_and_reads_back_its_parameter_sets() {
    let settings = Settings {
        width: 352,
        height: 288,
        frame_rate: [25, 1],
        rate_control: RateControl::ConstantQp(30),
        quality_level: 0,
        gop: 5,
    };
    let gpu = crate::Gpu::open(&Limits::default()).unwrap();
    let encoder = gpu.h264_encoder(None, &settings).unwrap();
    assert_eq!(encoder.plan().coded_extent, [352, 288]);
    let (sets, _) = encoder.parameter_sets();
    let sps = sets.unwrap().sps;
    assert_eq!(
        (sps.width, sps.height, sps.timing),
        (352, 288, Some((1, 50)))
    );
    assert_eq!(sps.max_num_reorder_frames, Some(0));
}

/// Needs a GPU, as [`opens_an_encoder_and_reads_back_its_parameter_sets`] says.
#[test]
#[ignore = "needs a GPU whose Vulkan driver encodes H.264"]
fn refuses_a_picture_no_device_takes() {
    let gpu = crate::Gpu::open(&Limits::default()).unwrap();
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
}
