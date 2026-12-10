use super::*;
use crate::decode::Codec;

fn format() -> Format {
    Format {
        codec: Codec::H264,
        profile_idc: 100,
        level_idc: 40,
        bit_depth: 8,
        coded_extent: [1920, 1088],
        crop: [0, 0, 1920, 1080],
        interlaced: false,
        slots: 5,
        references: 4,
    }
}

/// The answers NVIDIA's driver gave for H.264 decoding (vulkan-video-capabilities.md), with a
/// granularity and alignments of the usual sizes.
fn answer() -> Answer {
    Answer {
        min_extent: [48, 16],
        max_extent: [4096, 4096],
        granularity: [16, 16],
        max_dpb_slots: 17,
        max_references: 16,
        offset_alignment: 256,
        size_alignment: 256,
        flags: vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_COINCIDE.as_raw(),
        max_level: 15,
        max_picture_bytes: 64 * 1024 * 1024,
    }
}

#[test]
fn fits_a_stream_within_the_answers() {
    let caps = fit(&answer(), &format()).unwrap();
    assert!(caps.coincide);
    assert_eq!(caps.extent, [1920, 1088]);
    assert_eq!(caps.session_extent, [1920, 1088]);
    let small = Format {
        coded_extent: [64, 48],
        ..format()
    };
    let caps = fit(&answer(), &small).unwrap();
    assert_eq!((caps.extent, caps.session_extent), ([64, 48], [256, 256]));
    let caps = fit(
        &Answer {
            max_extent: [128, 4096],
            ..answer()
        },
        &small,
    )
    .unwrap();
    assert_eq!(caps.session_extent, [128, 256]);
    let coarse = Answer {
        granularity: [32, 64],
        flags: vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_DISTINCT.as_raw(),
        ..answer()
    };
    let tall = Format {
        coded_extent: [1920, 1104],
        ..format()
    };
    let caps = fit(&coarse, &tall).unwrap();
    assert!(!caps.coincide);
    assert_eq!(caps.extent, [1920, 1152]);
}

#[test]
fn refuses_a_stream_past_the_answers() {
    let refused = |a: Answer, f: Format, words: &str| {
        let Err(DecodeError::Unsupported(why)) = fit(&a, &f) else {
            panic!("{a:?} {f:?}")
        };
        assert!(why.contains(words), "{why}");
    };
    let small = Answer {
        max_extent: [1280, 720],
        ..answer()
    };
    refused(small, format(), "outside the device's sizes");
    let few = Answer {
        max_references: 2,
        ..answer()
    };
    refused(few, format(), "references");
    refused(
        answer(),
        Format {
            level_idc: 62,
            ..format()
        },
        "level_idc 62",
    );
    refused(
        answer(),
        Format {
            level_idc: 70,
            ..format()
        },
        "level_idc 70",
    );
    refused(
        Answer {
            flags: 0,
            ..answer()
        },
        format(),
        "neither way",
    );
    refused(
        Answer {
            granularity: [0, 16],
            ..answer()
        },
        format(),
        "granularity",
    );
    refused(
        Answer {
            size_alignment: 1 << 30,
            ..answer()
        },
        format(),
        "alignment",
    );
}

#[test]
fn copies_on_a_queue_beside_the_decoder() {
    let decode = vk::QueueFlags::VIDEO_DECODE_KHR.as_raw() | vk::QueueFlags::TRANSFER.as_raw();
    let h264 = vk::VideoCodecOperationFlagsKHR::DECODE_H264.as_raw();
    let graphics = vk::QueueFlags::GRAPHICS.as_raw() | vk::QueueFlags::TRANSFER.as_raw();
    let transfer = vk::QueueFlags::TRANSFER.as_raw();
    let op = vk::VideoCodecOperationFlagsKHR::DECODE_H264;
    // A transfer-only family that copies parts of images is preferred.
    let families = [
        (graphics, 0, 16, true),
        (transfer, 0, 2, true),
        (decode, h264, 1, true),
    ];
    assert_eq!(choose_families(&families, op), Some((2, 1)));
    // One that copies only whole images isn't.
    let families = [
        (graphics, 0, 16, true),
        (transfer, 0, 2, false),
        (decode, h264, 1, true),
    ];
    assert_eq!(choose_families(&families, op), Some((2, 0)));
    // With nothing else, the decode family copies, if it can.
    assert_eq!(
        choose_families(&[(decode, h264, 1, true)], op),
        Some((0, 0))
    );
    assert_eq!(choose_families(&[(decode, h264, 1, false)], op), None);
    // No family decodes H.264.
    assert_eq!(
        choose_families(&[(graphics, 0, 1, true), (decode, 0, 1, true)], op),
        None
    );
}

#[test]
fn sizes_an_av1_session_for_its_first_frame_past_the_picture_bound() {
    // A 256x144 stream whose sequence header claims 8192x8192 frames at 10 bits.
    let claimed = Format {
        codec: Codec::Av1,
        profile_idc: 0,
        level_idc: 0,
        bit_depth: 10,
        coded_extent: [8192, 8192],
        crop: [0, 0, 256, 144],
        interlaced: false,
        slots: 9,
        references: 7,
    };
    let roomy = Answer {
        max_extent: [8192, 8192],
        ..answer()
    };
    assert_eq!(fit(&roomy, &claimed).unwrap().extent, [256, 144]);
    // Within the bound, the sequence's largest frame sizes the session.
    let modest = Format {
        coded_extent: [3840, 2160],
        ..claimed
    };
    assert_eq!(fit(&roomy, &modest).unwrap().extent, [3840, 2160]);
}
