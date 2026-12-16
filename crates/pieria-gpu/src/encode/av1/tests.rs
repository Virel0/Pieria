use pieria_core::Limits;
use pieria_headers::av1::{SequenceHeader, kind, obus, temporal_units};

use super::units::TEMPORAL_DELIMITER;
use super::*;
use crate::encode::{
    EncoderCaps, FEEDBACK_NEEDED, RATE_CONTROL_CBR, RATE_CONTROL_DISABLED, RATE_CONTROL_VBR,
    RateControl, Segment, Settings, plan_av1, plan_for,
};

const IPP: &[u8] = include_bytes!("../../../tests/files/av1-ipp-8-64x64.obu");

/// What one NVIDIA driver answered, as far as the plan reads it.
pub(crate) fn caps() -> (EncoderCaps, Av1Caps) {
    let encoder = EncoderCaps {
        min_extent: [128, 128],
        max_extent: [8192, 8192],
        picture_granularity: [1, 1],
        input_granularity: [1, 1],
        max_dpb_slots: 17,
        max_active_references: 7,
        max_p_references: 7,
        bitstream_offset_alignment: 256,
        bitstream_size_alignment: 256,
        rate_control_modes: RATE_CONTROL_DISABLED | RATE_CONTROL_CBR | RATE_CONTROL_VBR,
        max_quality_levels: 7,
        max_bitrate: 120_000_000,
        feedback_flags: FEEDBACK_NEEDED,
        max_level: 19,
        min_qp: 1,
        max_qp: 255,
    };
    let av1 = Av1Caps {
        coded_picture_alignment: [8, 8],
        superblock_sizes: SUPERBLOCK_64 | SUPERBLOCK_128,
        max_single_reference_count: 7,
        single_reference_name_mask: 0x7F,
        min_q_index: 1,
        max_q_index: 255,
    };
    (encoder, av1)
}

fn settings(width: u32, height: u32, rate_control: RateControl) -> Settings {
    Settings {
        width,
        height,
        frame_rate: [30, 1],
        rate_control,
        quality_level: 0,
        gop: 60,
    }
}

pub(crate) fn plan(width: u32, height: u32) -> Plan {
    let (encoder, av1) = caps();
    let s = settings(width, height, RateControl::ConstantQp(120));
    plan_av1(Codec::Av1, &s, &encoder, &av1).unwrap()
}

#[test]
fn plans_av1_at_the_pictures_own_size() {
    let p = plan(1920, 1080);
    assert_eq!(p.picture_extent(), [1920, 1080]);
    assert_eq!(
        p.coded_extent,
        [1920, 1088],
        "allocated in whole macroblocks"
    );
    assert_eq!((p.level.std, p.level.idc), (8, 8), "level 4.0");
    assert_eq!(
        p.av1.map(|t| t.use_128x128_superblock),
        Some(false),
        "64 x 64 superblocks where offered"
    );
    assert!(p.h265.is_none());
    assert_eq!(p.bitstream_capacity % 256, 0);
    // A quantizer index past H.264's and H.265's 51 is one AV1 takes.
    let (encoder, av1) = caps();
    let s = settings(1920, 1080, RateControl::ConstantQp(200));
    assert!(plan_av1(Codec::Av1_10, &s, &encoder, &av1).is_ok());
    assert!(plan_for(Codec::Hevc, &s, &encoder, &Default::default()).is_err());
}

#[test]
fn plans_neither_av1_through_the_other_codecs_nor_them_through_av1() {
    let (encoder, av1) = caps();
    let s = settings(1920, 1080, RateControl::ConstantQp(30));
    assert!(matches!(
        plan_for(Codec::Av1, &s, &encoder, &Default::default()),
        Err(EncodeError::Unsupported(_))
    ));
    assert!(matches!(
        plan_av1(Codec::Hevc, &s, &encoder, &av1),
        Err(EncodeError::Unsupported(_))
    ));
}

#[test]
fn refuses_pictures_below_the_devices_smallest() {
    let (encoder, av1) = caps();
    let s = settings(64, 64, RateControl::ConstantQp(120));
    assert!(matches!(
        plan_av1(Codec::Av1, &s, &encoder, &av1),
        Err(EncodeError::Unsupported(_))
    ));
}

#[test]
fn levels_follow_annex_a() {
    let at = |w, h, fps, bitrate| level([w, h], [fps, 1], bitrate, 23).map(|l| l.idc);
    assert_eq!(at(352, 288, 25, 0).ok(), Some(0), "2.0");
    assert_eq!(at(1280, 720, 30, 0).ok(), Some(5), "3.1");
    assert_eq!(at(1920, 1080, 30, 0).ok(), Some(8), "4.0");
    assert_eq!(at(1920, 1080, 60, 0).ok(), Some(9), "4.1");
    assert_eq!(at(3840, 2160, 30, 0).ok(), Some(12), "5.0");
    assert_eq!(at(3840, 2160, 60, 0).ok(), Some(13), "5.1");
    // 25 Mbit/s at 1080p30 is past 4.0's 12 and 4.1's 20: 5.0's 30.
    assert_eq!(at(1920, 1080, 30, 25_000_000).ok(), Some(12));
    // A width past 4.0's 6,144 though its picture size fits.
    assert_eq!(at(6400, 300, 30, 0).ok(), Some(12));
    assert!(
        level([3840, 2160], [30, 1], 0, 9).is_err(),
        "past the device's"
    );
    assert!(
        level([16_385, 16], [30, 1], 0, 23).is_err(),
        "wider than any level"
    );
}

#[test]
fn takes_64_or_128_superblocks_and_only_a_last_frame_reference() {
    let (_, base) = caps();
    let only_128 = Av1Caps {
        superblock_sizes: SUPERBLOCK_128,
        ..base
    };
    assert_eq!(tools(&only_128).map(|t| t.use_128x128_superblock), Ok(true));
    for refused in [
        Av1Caps {
            superblock_sizes: 0,
            ..base
        },
        Av1Caps {
            single_reference_name_mask: 0x7E,
            ..base
        },
        Av1Caps {
            max_single_reference_count: 0,
            ..base
        },
        Av1Caps {
            min_q_index: 200,
            max_q_index: 100,
            ..base
        },
        Av1Caps {
            max_q_index: 256,
            ..base
        },
    ] {
        assert!(tools(&refused).is_err(), "{refused:?}");
    }
}

#[test]
fn refuses_sizes_the_driver_would_enlarge() {
    let (_, base) = caps();
    assert!(check_alignment([1920, 1080], &base).is_ok());
    assert!(check_alignment([1922, 1082], &base).is_ok());
    let sixteen = Av1Caps {
        coded_picture_alignment: [16, 16],
        ..base
    };
    assert!(check_alignment([1920, 1088], &sixteen).is_ok());
    // 1082 rounds up to 1088 at 8, a multiple of 16: the driver doesn't enlarge it.
    assert!(check_alignment([1920, 1082], &sixteen).is_ok());
    assert!(check_alignment([1920, 1080], &sixteen).is_err());
    for odd in [[12, 8], [128, 8], [0, 8]] {
        let caps = Av1Caps {
            coded_picture_alignment: odd,
            ..base
        };
        let expected = odd[0] == 0;
        assert_eq!(
            check_alignment([1920, 1080], &caps).is_ok(),
            expected,
            "{odd:?}"
        );
    }
}

/// The bits of a sequence header OBU, written as AV1's 5.5 reads them, for the headers
/// [`sequence_header`] makes, or with timing information of equal intervals: one operating
/// point, no decoder model, order hints, Main profile.
fn sequence_obu(s: &SequenceHeader) -> Vec<u8> {
    let mut w = Bits::default();
    w.put(3, u32::from(s.seq_profile));
    w.put(2, 0); // still_picture, reduced_still_picture_header
    match s.timing_info {
        Some(timing) => {
            w.put(1, 1);
            w.put(32, timing.num_units_in_display_tick);
            w.put(32, timing.time_scale);
            w.put(1, 1); // equal_picture_interval
            w.put(1, 1); // num_ticks_per_picture_minus_1 0 as uvlc( )
            w.put(1, 0); // decoder_model_info_present_flag
        }
        None => w.put(1, 0),
    }
    w.put(1, 0); // initial_display_delay_present_flag
    w.put(5, 0); // operating_points_cnt_minus_1
    let point = s.operating_points[0];
    w.put(12, u32::from(point.operating_point_idc));
    w.put(5, u32::from(point.seq_level_idx));
    if point.seq_level_idx > 7 {
        w.put(1, u32::from(point.seq_tier));
    }
    w.put(4, u32::from(s.frame_width_bits_minus_1));
    w.put(4, u32::from(s.frame_height_bits_minus_1));
    w.put(
        u32::from(s.frame_width_bits_minus_1) + 1,
        u32::from(s.max_frame_width_minus_1),
    );
    w.put(
        u32::from(s.frame_height_bits_minus_1) + 1,
        u32::from(s.max_frame_height_minus_1),
    );
    let flags = [
        s.frame_id_numbers_present,
        s.use_128x128_superblock,
        s.enable_filter_intra,
        s.enable_intra_edge_filter,
        s.enable_interintra_compound,
        s.enable_masked_compound,
        s.enable_warped_motion,
        s.enable_dual_filter,
        s.enable_order_hint,
        s.enable_jnt_comp,
        s.enable_ref_frame_mvs,
        s.seq_choose_screen_content_tools,
    ];
    flags.iter().for_each(|&f| w.put(1, u32::from(f)));
    w.put(1, u32::from(s.seq_force_screen_content_tools)); // 0: integer MVs are SELECT
    w.put(3, u32::from(s.order_hint_bits_minus_1));
    w.put(1, u32::from(s.enable_superres));
    w.put(1, u32::from(s.enable_cdef));
    w.put(1, u32::from(s.enable_restoration));
    let c = s.color_config;
    w.put(1, u32::from(c.high_bitdepth));
    w.put(1, 0); // mono_chrome
    w.put(1, 0); // color_description_present_flag
    w.put(1, u32::from(c.color_range));
    w.put(2, u32::from(c.chroma_sample_position));
    w.put(1, 0); // separate_uv_delta_q
    w.put(1, u32::from(s.film_grain_params_present));
    let payload = w.trailing();
    let mut obu = vec![(kind::SEQUENCE_HEADER << 3) | 0b010, payload.len() as u8];
    obu.extend_from_slice(&payload);
    obu
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    bit: u32,
}

impl Bits {
    fn put(&mut self, n: u32, value: u32) {
        for i in (0..n).rev() {
            if self.bit.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let b = (value >> i) & 1;
            *self.bytes.last_mut().unwrap() |= (b as u8) << (7 - self.bit % 8);
            self.bit += 1;
        }
    }

    /// `trailing_bits( )`: a one, then zeros to the byte's end.
    fn trailing(mut self) -> Vec<u8> {
        self.put(1, 1);
        self.bytes
    }
}

#[test]
fn takes_the_sequence_header_asked_for_and_says_when_the_driver_changed_a_tool() {
    let limits = Limits::default();
    for (width, height) in [(1920, 1080), (352, 288), (4000, 2000)] {
        let p = plan(width, height);
        let asked = sequence_header(&p);
        let obu = sequence_obu(&asked);
        assert_eq!(
            pieria_headers::av1::parse_sequence(&obu[2..]).as_ref(),
            Ok(&asked),
            "the test's writer"
        );
        assert_eq!(
            check_sequence_header(&obu, &p, &limits),
            Ok((obu.clone(), false))
        );
        let changed = sequence_obu(&SequenceHeader {
            enable_cdef: false,
            enable_ref_frame_mvs: false,
            ..asked.clone()
        });
        assert_eq!(
            check_sequence_header(&changed, &p, &limits),
            Ok((changed, true))
        );
    }
}

#[test]
fn refuses_a_sequence_header_with_values_a_driver_mustnt_change() {
    let limits = Limits::default();
    let p = plan(1920, 1080);
    let asked = sequence_header(&p);
    let mut ten_bit = asked.clone();
    ten_bit.color_config.high_bitdepth = true;
    let mut level = asked.clone();
    level.operating_points[0].seq_level_idx = 9;
    let changed = [
        SequenceHeader {
            order_hint_bits_minus_1: 6,
            ..asked.clone()
        },
        SequenceHeader {
            timing_info: Some(pieria_headers::av1::TimingInfo {
                num_units_in_display_tick: 1,
                time_scale: 30,
                equal_picture_interval: true,
                num_ticks_per_picture_minus_1: 0,
            }),
            ..asked.clone()
        },
        SequenceHeader {
            max_frame_height_minus_1: 1087,
            ..asked.clone()
        },
        ten_bit,
        level,
    ];
    for header in changed {
        let obu = sequence_obu(&header);
        assert!(
            check_sequence_header(&obu, &p, &limits).is_err(),
            "{header:?}"
        );
    }
    let obu = sequence_obu(&asked);
    let twice = [&obu[..], &obu].concat();
    assert!(check_sequence_header(&twice, &p, &limits).is_err());
    let after_delimiter = [&TEMPORAL_DELIMITER[..], &obu].concat();
    assert!(check_sequence_header(&after_delimiter, &p, &limits).is_err());
    let mut unsized_obu = obu.clone();
    unsized_obu[0] &= !0b010;
    assert!(check_sequence_header(&unsized_obu, &p, &limits).is_err());
    assert!(check_sequence_header(&[], &p, &limits).is_err());
}

/// The test stream's sequence header OBU, and each temporal unit's other OBUs, as a driver
/// hands them over: no temporal delimiter, no sequence header.
fn as_driver_gives(stream: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut header = Vec::new();
    let mut frames = Vec::new();
    for unit in temporal_units(stream, &Limits::default()).unwrap() {
        let mut frame = Vec::new();
        for obu in obus(unit).unwrap() {
            let bytes = &unit[obu.offset..obu.payload_offset + obu.payload.len()];
            match obu.obu_type {
                kind::SEQUENCE_HEADER => header = bytes.to_vec(),
                kind::TEMPORAL_DELIMITER => {}
                _ => frame.extend_from_slice(bytes),
            }
        }
        frames.push(frame);
    }
    (header, frames)
}

#[test]
fn writes_segments_of_temporal_units_that_read_back_as_the_stream() {
    let (header, frames) = as_driver_gives(IPP);
    assert_eq!(frames.len(), 4);
    let mut out = Vec::new();
    for segment in frames.chunks(2) {
        let mut s = Segment::av1(&mut out, &header, [64, 64], &Limits::default());
        for f in segment {
            s.picture(f).unwrap();
        }
        assert_eq!(s.pictures(), 2);
    }
    assert_eq!(
        out, IPP,
        "each unit a delimiter, the header before key frames"
    );
}

#[test]
fn refuses_frames_out_of_place_or_of_another_size() {
    let limits = Limits::default();
    let (header, frames) = as_driver_gives(IPP);
    let mut out = Vec::new();
    let inter_first = Segment::av1(&mut out, &header, [64, 64], &limits).picture(&frames[1]);
    assert!(inter_first.is_err(), "an inter frame can't start a segment");
    let mut s = Segment::av1(&mut out, &header, [64, 64], &limits);
    s.picture(&frames[0]).unwrap();
    assert!(
        s.picture(&frames[2]).is_err(),
        "a key frame inside a segment"
    );
    let mut s = Segment::av1(&mut out, &header, [64, 48], &limits);
    assert!(s.picture(&frames[0]).is_err(), "another size");
    let mut s = Segment::av1(&mut out, &header, [64, 64], &limits);
    let unsized_frame: Vec<u8> = {
        let mut f = frames[0].clone();
        f[0] &= !0b010;
        f
    };
    assert!(s.picture(&unsized_frame).is_err());
    let with_header = [&header[..], &frames[0]].concat();
    let mut s = Segment::av1(&mut out, &header, [64, 64], &limits);
    assert!(
        s.picture(&with_header).is_err(),
        "a sequence header from the driver"
    );
    let mut s = Segment::av1(&mut out, &header, [64, 64], &limits);
    assert!(s.picture(&[]).is_err());
}
