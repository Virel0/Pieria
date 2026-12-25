//! A driver's answers about its H.264, H.265 or AV1 encoder and the bytes it writes, all from
//! the input: any sizes, granularities, alignments, rate control modes, levels, QP ranges, H.265
//! block sizes and AV1 superblocks, references and alignments, against any settings, then any
//! bytes as parameter sets, sequence headers and pictures. Planning never panics, and a plan it
//! accepts stays within what the driver answered; every AV1 frame planned passes its check;
//! checking the driver's output never panics and a segment writes nothing but what it was given
//! (for AV1, besides a temporal delimiter a frame); padding never panics.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::encode::av1::{Av1Caps, check_frame, check_sequence_header, frame};
use pieria_gpu::encode::{
    Codec, EncoderCaps, H265Caps, RateControl, Segment, Settings, check_h265_picture,
    check_picture, h265_parameter_sets, pad_nv12, pad_p010, parameter_sets, plan, plan_av1,
    plan_for,
};

struct Input<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Input<'_> {
    fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }

    /// A size: often a plausible picture dimension, sometimes anything.
    fn size(&mut self) -> u32 {
        match self.byte() % 4 {
            0 => self.u32(),
            _ => u32::from(self.byte()) * 32 + u32::from(self.byte() % 32),
        }
    }

    fn u64(&mut self) -> u64 {
        u64::from(self.u32()) << (self.byte() % 33)
    }
}

fuzz_target!(|data: &[u8]| {
    let mut input = Input { bytes: data, at: 0 };
    let caps = EncoderCaps {
        min_extent: [input.size(), input.size()],
        max_extent: [input.size(), input.size()],
        picture_granularity: [input.size(), input.size()],
        input_granularity: [input.size(), input.size()],
        max_dpb_slots: u32::from(input.byte()),
        max_active_references: u32::from(input.byte()),
        max_p_references: u32::from(input.byte()),
        bitstream_offset_alignment: input.u64(),
        bitstream_size_alignment: input.u64(),
        rate_control_modes: u32::from(input.byte()),
        max_quality_levels: u32::from(input.byte()),
        max_bitrate: input.u64(),
        feedback_flags: u32::from(input.byte()),
        max_level: u32::from(input.byte()),
        min_qp: i32::from(input.byte() as i8),
        max_qp: i32::from(input.byte() as i8),
    };
    let rate_control = match input.byte() % 3 {
        0 => RateControl::ConstantQp(input.byte()),
        1 => RateControl::Cbr(input.u64()),
        _ => RateControl::Vbr(input.u64()),
    };
    let settings = Settings {
        sample_aspect_ratio: None,
        width: input.size(),
        height: input.size(),
        frame_rate: [input.u32(), input.u32()],
        rate_control,
        quality_level: u32::from(input.byte() % 8),
        gop: input.u32() % 1000,
    };
    if let Ok(plan) = plan(&settings, &caps) {
        let [w, h] = plan.coded_extent;
        assert!(w >= settings.width && h >= settings.height);
        assert!(w % 16 == 0 && h % 16 == 0);
        assert!((caps.min_extent[0]..=caps.max_extent[0]).contains(&w));
        assert!((caps.min_extent[1]..=caps.max_extent[1]).contains(&h));
        assert!(plan.level.std <= caps.max_level);
        assert!(settings.quality_level < caps.max_quality_levels);
        assert!(plan.max_bitrate <= caps.max_bitrate || plan.max_bitrate == 0);
        assert!(caps.max_dpb_slots >= 2 && caps.max_active_references >= 1);
        assert_eq!(plan.bitstream_capacity % caps.bitstream_size_alignment.max(1), 0);
        assert!((4..=16).contains(&plan.log2_max_frame_num));
    }
    let rest = data.get(input.at.min(data.len())..).unwrap_or(&[]);
    let _ = parameter_sets(rest, &settings);
    let idr = rest.first().is_some_and(|b| b & 1 == 1);
    let _ = check_picture(rest, idr);
    let (params, pictures) = rest.split_at(rest.len() / 3);
    let mut out = Vec::new();
    let mut segment = Segment::new(&mut out, params);
    for picture in pictures.split(|&b| b == 0xFF) {
        let _ = segment.picture(picture);
    }
    let written = segment.bytes();
    assert_eq!(written, out.len() as u64);
    assert!(written <= (params.len() + pictures.len()) as u64);
    let size = [u32::from(input.byte() % 64), u32::from(input.byte() % 64)];
    let coded = [u32::from(input.byte() % 80), u32::from(input.byte() % 80)];
    let mut padded = vec![0u8; usize::from(input.byte()) * 40];
    pad_nv12(rest, size, coded, &mut padded);
    pad_p010(rest, size, coded, &mut padded);

    let codec = if input.byte() % 2 == 0 { Codec::Hevc } else { Codec::Hevc10 };
    let h265 = H265Caps {
        ctb_sizes: u32::from(input.byte()),
        transform_block_sizes: u32::from(input.byte()),
        std_syntax_flags: input.u32(),
    };
    let planned = plan_for(codec, &settings, &caps, &h265);
    if let Ok(plan) = &planned {
        let [w, h] = plan.coded_extent;
        assert!(w >= settings.width && h >= settings.height);
        assert!(plan.level.std <= caps.max_level);
        let t = plan.h265.unwrap();
        assert!((4..=6).contains(&t.log2_ctb) && h265.ctb_sizes >> (t.log2_ctb - 4) & 1 == 1);
        assert!(t.amp);
        assert!(t.log2_min_tb < t.log2_min_cb && t.log2_min_cb <= t.log2_ctb);
        assert!(t.log2_min_tb <= t.log2_max_tb && t.log2_max_tb <= t.log2_ctb.min(5));
        assert_eq!(t.depth, t.log2_ctb - t.log2_min_tb);
        assert_eq!(plan.bitstream_capacity % caps.bitstream_size_alignment.max(1), 0);
        let _ = h265_parameter_sets(rest, plan);
    }
    let _ = check_h265_picture(rest, idr);
    let mut out = Vec::new();
    let mut segment = Segment::for_codec(codec, &mut out, params);
    for picture in pictures.split(|&b| b == 0xFF) {
        let _ = segment.picture(picture);
    }
    assert_eq!(segment.bytes(), out.len() as u64);

    av1(&mut input, &settings, &caps, rest, params, pictures);
});

/// AV1's plan from the input's answers, every frame of a segment checked, and any bytes as the
/// driver's sequence header and frames.
fn av1(
    input: &mut Input<'_>,
    settings: &Settings,
    caps: &EncoderCaps,
    rest: &[u8],
    params: &[u8],
    pictures: &[u8],
) {
    let av1 = Av1Caps {
        coded_picture_alignment: [u32::from(input.byte()), u32::from(input.byte())],
        superblock_sizes: u32::from(input.byte() % 4),
        max_single_reference_count: u32::from(input.byte() % 8),
        single_reference_name_mask: u32::from(input.byte()),
        min_q_index: u32::from(input.byte()),
        max_q_index: u32::from(input.byte()) + u32::from(input.byte() % 2) * 200,
    };
    let codec = if input.byte() % 2 == 0 { Codec::Av1 } else { Codec::Av1_10 };
    let limits = Limits::default();
    if let Ok(plan) = plan_av1(codec, settings, caps, &av1) {
        let [w, h] = plan.coded_extent;
        assert!(w >= settings.width && h >= settings.height);
        assert!((caps.min_extent[0]..=caps.max_extent[0]).contains(&w));
        assert!(settings.width >= caps.min_extent[0] && settings.height >= caps.min_extent[1]);
        assert!(plan.level.std <= caps.max_level && plan.level.std <= 19);
        assert_eq!(plan.picture_extent(), [settings.width, settings.height]);
        let tools = plan.av1.unwrap();
        assert!(av1.superblock_sizes & 3 != 0 && av1.single_reference_name_mask & 1 == 1);
        for position in 0..settings.gop.min(300) {
            assert_eq!(
                check_frame(
                    &frame(position, av1.single_reference_name_mask),
                    settings.rate_control,
                    &tools,
                )
                .is_ok(),
                match settings.rate_control {
                    RateControl::ConstantQp(q) =>
                        (av1.min_q_index..=av1.max_q_index).contains(&u32::from(q)),
                    _ => true,
                },
            );
        }
        if let Ok((header, _)) = check_sequence_header(rest, &plan, &limits) {
            assert!(header.len() <= rest.len());
        }
    }
    let mut out = Vec::new();
    let size = [settings.width % 4096, settings.height % 4096];
    let mut segment = Segment::av1(&mut out, params, size, &limits);
    let mut frames = 0u64;
    for picture in pictures.split(|&b| b == 0xFF) {
        frames += 1;
        let _ = segment.picture(picture);
    }
    let written = segment.bytes();
    assert_eq!(written, out.len() as u64);
    assert!(written <= (params.len() + pictures.len()) as u64 + 2 * frames);
}
