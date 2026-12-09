use super::*;
use crate::hevc::build::{Fields, SpsSpec, unit};
use crate::test_bits::ue;

#[test]
fn reads_every_field_of_a_plain_set() {
    let s = SpsSpec::default().read().unwrap();
    assert_eq!(s.profile_tier_level.general.profile_idc, 1);
    assert!(s.profile_tier_level.general.conforms_to(2));
    assert_eq!(s.profile_tier_level.general_level_idc, 90);
    assert_eq!((s.chroma_format_idc, s.chroma_array_type()), (1, 1));
    assert_eq!(
        (s.pic_width_in_luma_samples, s.pic_height_in_luma_samples),
        (64, 64)
    );
    assert_eq!((s.max_pic_order_cnt_lsb(), s.min_cb_log2_size()), (256, 3));
    assert_eq!(
        (
            s.ctb_log2_size(),
            s.min_tb_log2_size(),
            s.max_tb_log2_size()
        ),
        (6, 2, 5)
    );
    assert_eq!((s.pic_width_in_ctbs(), s.pic_size_in_ctbs()), (1, 1));
    assert_eq!(s.highest_ordering().max_num_reorder_pics, 2);
    assert_eq!(s.highest_ordering().max_latency_pictures(), None);
    assert!(s.sample_adaptive_offset_enabled && s.sps_temporal_mvp_enabled);
    assert_eq!((s.scaling_lists(), s.vui.clone()), (None, None));
    assert_eq!(sequence_id(&SpsSpec::default().nal()), Ok(0));
    let s = SpsSpec {
        id: 15,
        ..SpsSpec::default()
    };
    assert_eq!(sequence_id(&s.nal()), Ok(15));
}

#[test]
fn lower_sub_layers_take_the_highests_buffering_unless_sent() {
    let s = SpsSpec {
        sub_layers: 2,
        ordering: vec![(4, 3, 5)],
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    assert_eq!(s.sub_layer_ordering.len(), 3);
    assert!(
        s.sub_layer_ordering
            .iter()
            .all(|o| o.max_num_reorder_pics == 3)
    );
    // SpsMaxLatencyPictures = reorder + latency_plus1 − 1 (7-9).
    assert_eq!(s.highest_ordering().max_latency_pictures(), Some(7));
    let s = SpsSpec {
        sub_layers: 1,
        ordering: vec![(2, 0, 0), (4, 1, 0)],
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let buffering: Vec<u8> = s
        .sub_layer_ordering
        .iter()
        .map(|o| o.max_dec_pic_buffering_minus1)
        .collect();
    assert_eq!(buffering, [2, 4]);
    // Less buffering for a higher sub-layer is refused.
    let falling = SpsSpec {
        sub_layers: 1,
        ordering: vec![(4, 1, 0), (2, 0, 0)],
        ..SpsSpec::default()
    };
    assert!(falling.read().is_err());
}

#[test]
fn refuses_values_out_of_range() {
    let base = SpsSpec::default();
    let cases = [
        SpsSpec {
            sub_layers: 7,
            ..base.clone()
        },
        SpsSpec {
            id: 16,
            ..base.clone()
        },
        SpsSpec {
            chroma: 4,
            ..base.clone()
        },
        SpsSpec {
            depths: (9, 0),
            ..base.clone()
        },
        SpsSpec {
            lsb_minus4: 13,
            ..base.clone()
        },
        SpsSpec {
            ordering: vec![(16, 0, 0)],
            ..base.clone()
        },
        SpsSpec {
            ordering: vec![(2, 3, 0)],
            ..base.clone()
        },
        // Coding tree blocks of 8x8, and of 128x128.
        SpsSpec {
            blocks: [0, 0, 0, 0, 0, 0],
            ..base.clone()
        },
        SpsSpec {
            blocks: [1, 3, 0, 3, 0, 0],
            ..base.clone()
        },
        // Transform blocks as large as the smallest coding block, and larger than 32x32.
        SpsSpec {
            blocks: [0, 3, 1, 2, 0, 0],
            ..base.clone()
        },
        SpsSpec {
            blocks: [0, 3, 0, 4, 0, 0],
            ..base.clone()
        },
        // A transform hierarchy deeper than from the block down to the smallest transform.
        SpsSpec {
            blocks: [0, 3, 0, 3, 5, 0],
            ..base.clone()
        },
        SpsSpec {
            size: (60, 64),
            ..base.clone()
        },
        SpsSpec {
            size: (0, 64),
            ..base.clone()
        },
        // Eight chroma columns each side is the whole 4:2:0 picture's width.
        SpsSpec {
            window: Some([16, 16, 0, 0]),
            ..base.clone()
        },
        SpsSpec {
            sets: vec![ue(65)],
            ..base.clone()
        },
        // A set of 5 pictures with a buffer of 5 (minus1 4).
        SpsSpec {
            sets: explicit_set(5, 0),
            ..base.clone()
        },
        // 33 long-term pictures.
        SpsSpec {
            long_term: Some(vec![ue(33)]),
            ..base.clone()
        },
        // The 3D extension.
        SpsSpec {
            extension: Some(vec![(0, 1), (0, 1), (1, 1), (0, 1), (0, 4)]),
            ..base.clone()
        },
        SpsSpec {
            extension: Some(vec![(0, 1), (0, 1), (0, 1), (1, 1), (0, 4)]),
            ..base
        },
    ];
    for (i, spec) in cases.iter().enumerate() {
        assert!(spec.read().is_err(), "case {i}");
    }
}

/// `num_short_term_ref_pic_sets` 1, one set of `negatives` pictures one apart, all used, and
/// `positives` after.
fn explicit_set(negatives: u64, positives: u64) -> Fields {
    let mut f = vec![ue(1), ue(negatives), ue(positives)];
    for _ in 0..negatives + positives {
        f.extend([ue(0), (1, 1)]);
    }
    f
}

#[test]
fn reads_the_candidate_sets_and_long_term_pictures() {
    let s = SpsSpec {
        sets: explicit_set(2, 1),
        long_term: Some(vec![ue(2), (5, 8), (1, 1), (200, 8), (0, 1)]),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let set = &s.short_term_ref_pic_sets[0];
    let deltas: Vec<i32> = set
        .negative
        .iter()
        .chain(&set.positive)
        .map(|e| e.delta_poc)
        .collect();
    assert_eq!(deltas, [-1, -2, 1]);
    let lt = s.long_term_ref_pics.unwrap();
    assert_eq!(
        lt[0],
        LongTermRefPicSps {
            lt_ref_pic_poc_lsb_sps: 5,
            used_by_curr_pic_lt_sps: true
        }
    );
    assert_eq!(lt[1].lt_ref_pic_poc_lsb_sps, 200);
}

#[test]
fn scaling_lists_fall_back_to_the_defaults() {
    let s = SpsSpec {
        scaling: Some(None),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    assert_eq!(s.scaling_lists(), Some(ScalingLists::DEFAULT));
}

#[test]
fn reads_pcm_and_the_range_extension() {
    // 8-bit PCM samples in 8x8 to 32x32 blocks.
    let pcm = vec![(7, 4), (7, 4), ue(0), ue(2), (1, 1)];
    let s = SpsSpec {
        pcm: Some(pcm.clone()),
        extension: Some(vec![
            (1, 1),
            (0, 1),
            (0, 1),
            (0, 1),
            (0, 4),
            (0b1_0000_0101, 9),
        ]),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let p = s.pcm.unwrap();
    assert_eq!(p.log2_diff_max_min_pcm_luma_coding_block_size, 2);
    assert!(p.pcm_loop_filter_disabled);
    let e = s.range_extension.unwrap();
    assert!(e.transform_skip_rotation_enabled && e.high_precision_offsets_enabled);
    assert!(e.cabac_bypass_alignment_enabled && !e.implicit_rdpcm_enabled);
    // 9-bit PCM samples in 8-bit pictures, and PCM blocks of 64x64.
    let deep = SpsSpec {
        pcm: Some(vec![(8, 4), (7, 4), ue(0), ue(0), (0, 1)]),
        ..SpsSpec::default()
    };
    assert!(deep.read().is_err());
    let large = SpsSpec {
        pcm: Some(vec![(7, 4), (7, 4), ue(0), ue(3), (0, 1)]),
        ..SpsSpec::default()
    };
    assert!(large.read().is_err());
}

/// A VUI with a 4:3 sample aspect ratio, BT.709 colours in full range, chroma located at 2,
/// a default display window, 24 pictures a second with NAL HRD parameters of two schedules,
/// and a bitstream restriction.
fn vui() -> Fields {
    let mut f = vec![
        (1, 1),
        (14, 8),
        (1, 1),
        (1, 1),
        (1, 1),
        (5, 3),
        (1, 1),
        (1, 1),
    ];
    f.extend([(1, 8), (1, 8), (1, 8), (1, 1), ue(2), ue(2), (0, 3)]);
    f.extend([(1, 1), ue(0), ue(0), ue(4), ue(4)]);
    f.extend([(1, 1), (1, 32), (24, 32), (0, 1), (1, 1)]);
    // hrd_parameters( 1, 0 ): NAL only, no sub-picture parameters, scales 1 and 2, delay
    // lengths of 24 bits; one sub-layer, not fixed rate, not low delay, two schedules.
    f.extend([
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 4),
        (2, 4),
        (23, 5),
        (23, 5),
        (23, 5),
    ]);
    f.extend([(0, 1), (0, 1), (0, 1), ue(1)]);
    f.extend([ue(999), ue(1999), (0, 1), ue(4999), ue(9999), (1, 1)]);
    f.extend([
        (1, 1),
        (0, 1),
        (1, 1),
        (1, 1),
        ue(0),
        ue(2),
        ue(1),
        ue(15),
        ue(15),
    ]);
    f
}

#[test]
fn reads_the_vui_with_its_hrd() {
    let s = SpsSpec {
        vui: Some(vui()),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let v = s.vui.unwrap();
    assert_eq!(v.sample_aspect_ratio(), Some((4, 3)));
    let colour = v.colour().unwrap();
    assert_eq!(
        (colour.primaries, colour.matrix, colour.full_range),
        (1, 1, true)
    );
    assert_eq!(v.chroma_sample_loc, Some((2, 2)));
    assert_eq!(v.default_display_window, Some([0, 0, 4, 4]));
    let timing = v.timing.unwrap();
    assert_eq!((timing.num_units_in_tick, timing.time_scale), (1, 24));
    let hrd = timing.hrd.unwrap();
    assert!(hrd.nal_hrd_parameters_present && !hrd.vcl_hrd_parameters_present);
    assert_eq!((hrd.bit_rate_scale, hrd.cpb_size_scale), (1, 2));
    let schedules = &hrd.sub_layers[0].nal;
    assert_eq!(schedules.len(), 2);
    assert_eq!(
        (schedules[1].bit_rate_value_minus1, schedules[1].cbr),
        (4999, true)
    );
    let restriction = v.restriction.unwrap();
    assert!(!restriction.tiles_fixed_structure && restriction.restricted_ref_pic_lists);
    assert!(restriction.motion_vectors_over_pic_boundaries);
    assert_eq!(restriction.max_bytes_per_pic_denom, 2);
    // A chroma sample location of 6 is refused.
    let mut bad = vui();
    bad[12] = ue(6);
    assert!(
        SpsSpec {
            vui: Some(bad),
            ..SpsSpec::default()
        }
        .read()
        .is_err()
    );
}

#[test]
fn a_probe_keeps_what_it_read_before_the_vui_went_wrong() {
    // The VUI ends inside its timing information: refused for decoding, but a probe keeps the
    // colours read before.
    let mut f = SpsSpec::default().fields();
    f.pop(); // the extension flag
    f.pop(); // the VUI flag
    f.extend([
        (1, 1),
        (0, 1),
        (0, 1),
        (1, 1),
        (5, 3),
        (0, 1),
        (1, 1),
        (9, 8),
        (16, 8),
        (9, 8),
    ]);
    f.extend([(0, 1), (0, 1), (0, 1), (0, 1), (0, 1), (1, 1), (1, 16)]);
    let nal = unit(33, &f);
    assert!(parse_sequence(&nal, &Limits::default()).is_err());
    let s = read_unchecked(&nal).unwrap();
    let colour = s.vui.unwrap().colour().unwrap();
    assert_eq!((colour.primaries, colour.transfer), (9, 16));
}

#[test]
fn holds_the_picture_within_the_limits() {
    let spec = SpsSpec {
        size: (1920, 1080),
        ..SpsSpec::default()
    };
    assert!(spec.read().is_ok());
    // 240 x 135 coding blocks of 8x8.
    let limits = Limits {
        max_elements: 240 * 135 - 1,
        ..Limits::default()
    };
    assert!(parse_sequence(&spec.nal(), &limits).is_err());
}

#[test]
fn refuses_other_units_and_layers() {
    let mut nal = SpsSpec::default().nal();
    assert!(parse_sequence(&nal[..1], &Limits::default()).is_err());
    nal[0] = 34 << 1;
    assert!(parse_sequence(&nal, &Limits::default()).is_err());
    let mut nal = SpsSpec::default().nal();
    nal[1] |= 1 << 3; // nuh_layer_id 1
    assert!(parse_sequence(&nal, &Limits::default()).is_err());
    // Cut short anywhere, a set is refused.
    let full = SpsSpec {
        vui: Some(vui()),
        ..SpsSpec::default()
    }
    .nal();
    for end in 0..full.len() - 1 {
        assert!(
            parse_sequence(&full[..end], &Limits::default()).is_err(),
            "{end}"
        );
    }
}
