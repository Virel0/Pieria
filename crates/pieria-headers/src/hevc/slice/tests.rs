use super::*;
use crate::hevc::build::{Fields, SpsSpec, pps, pps_rest, pps_start, unit};
use crate::hevc::sps::SubLayerOrdering;
use crate::test_bits::{se, ue};

/// The sequence the tests use: 64x64 in one block, order count LSBs of 8 bits, a buffer of 5,
/// SAO and temporal MVP on.
fn sps() -> Sps {
    SpsSpec::default().read().unwrap()
}

/// A picture parameter set of `extra` extra slice header bits and the weighted prediction flags.
fn picture(sps: &Sps, weighted: (bool, bool)) -> Pps {
    let mut f = pps_start(0, 0, weighted);
    f.extend(pps_rest());
    pps(&f, sps).unwrap()
}

fn slice(nal_type: u8, fields: &[(u64, u32)], sps: &Sps, pps: &Pps) -> Result<SliceHeader, Error> {
    // The alignment bit; the stop bit unit() ends with stands for the slice data.
    let mut f = fields.to_vec();
    f.push((1, 1));
    parse_slice_header(&unit(nal_type, &f), sps, pps, None, &Limits::default())
}

/// The end of a slice header after its reference fields: SAO both off, the QP delta, and the
/// loop filter flag the deblocking filter (on) asks for.
fn tail(qp_delta: i64) -> Fields {
    vec![(0, 1), (0, 1), se(qp_delta), (1, 1)]
}

#[test]
fn an_idr_slice() {
    let (sps, pps) = (sps(), picture(&sps(), (false, false)));
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(-3));
    let s = slice(NalHeader::IDR_W_RADL, &f, &sps, &pps).unwrap();
    assert_eq!(
        (s.slice_type, s.slice_qp_delta, s.slice_pic_order_cnt_lsb),
        (SliceType::I, -3, 0)
    );
    assert!(s.first_slice_segment_in_pic && s.pic_output_flag);
    assert_eq!(s.short_term_set(&sps), None);
    // 16 header bits, 15 of fields, the alignment bit, and zeros to the byte.
    assert_eq!((s.header_bits, s.data_offset), (32, 4));
    assert_eq!(slice_pps_id(&unit(NalHeader::IDR_W_RADL, &f)), Ok(0));
}

/// A P slice's fields up to its SAO flags: order count LSB `lsb`, its own set of one picture
/// just before it, temporal MVP on.
fn p_start(lsb: u64) -> Fields {
    vec![
        (1, 1),
        ue(0),
        ue(1),
        (lsb, 8),
        (0, 1),
        ue(1),
        ue(0),
        ue(0),
        (1, 1),
        (1, 1),
    ]
}

#[test]
fn a_p_slice_with_its_own_set() {
    let (sps, pps) = (sps(), picture(&sps(), (false, false)));
    let mut f = p_start(7);
    f.extend([(0, 1), (0, 1), (0, 1), ue(0), se(2), (1, 1)]);
    let s = slice(NalHeader::TRAIL_R, &f, &sps, &pps).unwrap();
    assert_eq!((s.slice_type, s.slice_pic_order_cnt_lsb), (SliceType::P, 7));
    let set = s.short_term_set(&sps).unwrap();
    assert_eq!(set.negative[0].delta_poc, -1);
    // st_ref_pic_set( 0 ): ue(1), ue(0), ue(0) and a flag.
    assert_eq!(s.st_rps_bits, 3 + 1 + 1 + 1);
    assert_eq!(
        (s.num_pic_total_curr(&sps), s.num_ref_idx_l0_active_minus1),
        (1, 0)
    );
    assert!(s.slice_temporal_mvp_enabled && s.collocated_from_l0);
}

#[test]
fn a_b_slice_with_lists_weights_and_a_collocated_picture() {
    // The sequence's set: two pictures before and one after, all used.
    let sets = vec![
        ue(1),
        ue(2),
        ue(1),
        ue(0),
        (1, 1),
        ue(1),
        (1, 1),
        ue(0),
        (1, 1),
    ];
    let sps = SpsSpec {
        sets,
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let mut f = pps_start(0, 0, (false, true));
    f.extend(pps_rest());
    f[24] = (1, 1); // lists_modification_present_flag
    let pps = pps(&f, &sps).unwrap();
    let mut f = vec![(1, 1), ue(0), ue(0), (9, 8), (1, 1), (1, 1), (0, 1), (0, 1)];
    // Two active references each way, explicit lists (2 bits an entry, of 3 pictures).
    f.extend([
        (1, 1),
        ue(1),
        ue(1),
        (1, 1),
        (2, 2),
        (0, 2),
        (1, 1),
        (1, 2),
        (1, 2),
    ]);
    // mvd_l1_zero, collocated from list 1's entry 1.
    f.extend([(1, 1), (0, 1), ue(1)]);
    // Weights: denominators 6 and 6, list 0 luma for entry 1, chroma for entry 0; list 1 none.
    f.extend([ue(6), se(0), (0, 1), (1, 1), (1, 1), (0, 1)]);
    f.extend([
        se(-1),
        se(-200),
        se(4),
        se(511),
        se(-2),
        se(3),
        (0, 2),
        (0, 2),
    ]);
    f.extend([ue(2), se(0), (1, 1)]);
    let s = slice(NalHeader::TRAIL_N, &f, &sps, &pps).unwrap();
    assert_eq!(
        (s.slice_type, s.short_term_ref_pic_set_idx),
        (SliceType::B, 0)
    );
    assert_eq!(s.list_entry_l0, Some(vec![2, 0]));
    assert_eq!(s.list_entry_l1, Some(vec![1, 1]));
    assert!(s.mvd_l1_zero && !s.collocated_from_l0);
    assert_eq!(s.collocated_ref_idx, 1);
    let w = s.pred_weight_table.unwrap();
    assert_eq!(w.l0[0].chroma, Some([(-1, -200), (4, 511)]));
    assert_eq!((w.l0[0].luma, w.l0[1].luma), (None, Some((-2, 3))));
    assert_eq!(w.l1, [PredWeight::default(); 2]);
    assert_eq!(s.five_minus_max_num_merge_cand, 2);
}

#[test]
fn long_term_pictures_from_the_sequence_and_the_slice() {
    let long_term = Some(vec![ue(2), (10, 8), (1, 1), (20, 8), (0, 1)]);
    let sps = SpsSpec {
        long_term,
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let pps = picture(&sps, (false, false));
    let mut f = p_start(30);
    f.pop(); // temporal MVP comes after the long-term pictures
    // One from the sequence (index 1, no MSB), one given (LSB 5, used, MSB cycle 2).
    f.extend([
        ue(1),
        ue(1),
        (1, 1),
        (0, 1),
        (5, 8),
        (1, 1),
        (1, 1),
        ue(2),
        (0, 1),
    ]);
    f.extend([(0, 1), (0, 1), (0, 1), ue(0), se(0), (1, 1)]);
    let s = slice(NalHeader::TRAIL_R, &f, &sps, &pps).unwrap();
    assert_eq!(s.num_long_term_sps, 1);
    assert_eq!(
        (
            s.long_term[0].poc_lsb_lt,
            s.long_term[0].used_by_curr_pic_lt
        ),
        (20, false)
    );
    assert_eq!(
        (
            s.long_term[1].poc_lsb_lt,
            s.long_term[1].delta_poc_msb_cycle_lt
        ),
        (5, 2)
    );
    assert_eq!(s.num_pic_total_curr(&sps), 2);
    // Four long-term pictures and the short-term one: more than the buffer of 5 less one.
    let mut f = p_start(30);
    f.pop();
    f.extend([ue(0), ue(4)]);
    for _ in 0..4 {
        f.extend([(5, 8), (1, 1), (0, 1)]);
    }
    f.extend([(0, 1), (0, 1), (0, 1), (0, 1), ue(0), se(0), (1, 1)]);
    assert!(slice(NalHeader::TRAIL_R, &f, &sps, &pps).is_err());
}

#[test]
fn dependent_segments_and_entry_points() {
    let sps = SpsSpec {
        size: (64, 256),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let mut f = pps_start(0, 0, (false, false));
    f[2] = (1, 1); // dependent_slice_segments_enabled_flag
    f.extend(pps_rest());
    f[20] = (1, 1); // entropy_coding_sync_enabled_flag
    let pps = pps(&f, &sps).unwrap();
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(0));
    f.extend([ue(2), ue(9), (100, 10), (200, 10)]);
    f.push((1, 1));
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    let first = parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).unwrap();
    assert_eq!(first.entry_point_offset_minus1, [100, 200]);
    // A dependent segment at block 2 (2 bits of address) with one entry point.
    let f = vec![
        (0, 1),
        (0, 1),
        ue(0),
        (1, 1),
        (2, 2),
        ue(1),
        ue(3),
        (5, 4),
        (1, 1),
    ];
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    let s = parse_slice_header(&nal, &sps, &pps, Some(&first), &Limits::default()).unwrap();
    assert!(s.dependent_slice_segment && !s.first_slice_segment_in_pic);
    assert_eq!(
        (s.slice_segment_address, s.slice_qp_delta),
        (2, first.slice_qp_delta)
    );
    assert_eq!(s.entry_point_offset_minus1, [5]);
    assert!(parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).is_err());
    // Four entry points in a picture four blocks high.
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(0));
    f.extend([ue(4), ue(0), (0, 1), (0, 1), (0, 1), (0, 1), (1, 1)]);
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    assert!(parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).is_err());
}

#[test]
fn data_offsets_count_emulation_prevention() {
    // Two entry points of 24 bits, 0 and 1: the header's RBSP holds zero bytes followed by a
    // small one, which the NAL unit stores with emulation prevention bytes.
    let sps = SpsSpec {
        size: (64, 256),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let mut f = pps_start(0, 0, (false, false));
    f.extend(pps_rest());
    f[20] = (1, 1); // entropy_coding_sync_enabled_flag
    let pps = pps(&f, &sps).unwrap();
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(0));
    f.extend([ue(2), ue(23), (0, 24), (1, 24), (1, 1)]);
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    let s = parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).unwrap();
    assert_eq!(s.entry_point_offset_minus1, [0, 1]);
    let escapes = (nal.len() - 2 - crate::nal::rbsp(&nal[2..]).len()) as u64;
    assert!(escapes > 0);
    assert_eq!(s.header_bits % 8, 0);
    assert_eq!(s.data_offset, s.header_bits / 8 + escapes);
}

#[test]
fn refuses_impossible_slices() {
    let (sps, pps) = (sps(), picture(&sps(), (false, false)));
    let refused = |nal_type, f: Fields| slice(nal_type, &f, &sps, &pps).is_err();
    // A slice type of 3; a P slice in an IDR picture.
    assert!(refused(
        NalHeader::IDR_W_RADL,
        vec![(1, 1), (0, 1), ue(0), ue(3)]
    ));
    assert!(refused(
        NalHeader::IDR_W_RADL,
        [vec![(1, 1), (0, 1), ue(0), ue(1)], tail(0)].concat()
    ));
    // A P slice whose set holds no picture it uses.
    let f = vec![
        (1, 1),
        ue(0),
        ue(1),
        (7, 8),
        (0, 1),
        ue(1),
        ue(0),
        ue(0),
        (0, 1),
        (1, 1),
    ];
    assert!(refused(NalHeader::TRAIL_R, [f, tail(0)].concat()));
    // A QP of 52, and of −1 at 8 bits.
    assert!(refused(
        NalHeader::IDR_N_LP,
        [vec![(1, 1), (0, 1), ue(0), ue(2)], tail(26)].concat()
    ));
    assert!(refused(
        NalHeader::IDR_N_LP,
        [vec![(1, 1), (0, 1), ue(0), ue(2)], tail(-27)].concat()
    ));
    // A sequence set named where the sequence has none.
    let f = vec![(1, 1), ue(0), ue(1), (7, 8), (1, 1)];
    assert!(refused(NalHeader::TRAIL_R, f));
    // The alignment bit 0.
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(0));
    f.push((0, 1));
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    assert!(parse_slice_header(&nal, &sps, &pps, None, &Limits::default()).is_err());
    // A segment starting at block 3 of a picture of 3 (2 bits of address).
    let wide = SpsSpec {
        size: (192, 64),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let nal = unit(
        NalHeader::IDR_W_RADL,
        &[(0, 1), (0, 1), ue(0), (3, 2), ue(2), (1, 1)],
    );
    assert!(parse_slice_header(&nal, &wide, &pps, None, &Limits::default()).is_err());
    // Reserved and parameter set NAL unit types aren't slices.
    assert!(slice_pps_id(&unit(22, &[(1, 1), ue(0)])).is_err());
    assert!(slice_pps_id(&unit(33, &[(1, 1), ue(0)])).is_err());
}

#[test]
fn a_lower_sub_layer_sets_its_references_against_the_highest_buffer() {
    // Two sub-layers buffering 2 and 5 pictures: a sub-layer 0 picture may keep pictures of
    // sub-layer 1 in its set, up to the larger buffer (7.4.8).
    let mut sps = sps();
    sps.sps_max_sub_layers_minus1 = 1;
    let ordering = |max_dec_pic_buffering_minus1| SubLayerOrdering {
        max_dec_pic_buffering_minus1,
        ..SubLayerOrdering::default()
    };
    sps.sub_layer_ordering = vec![ordering(1), ordering(4)];
    let pps = picture(&sps, (false, false));
    // Its own set of `n` pictures before it, the first used, the rest kept.
    let with = |n: u64| {
        let mut f = vec![(1, 1), ue(0), ue(1), (7, 8), (0, 1), ue(n), ue(0)];
        for i in 0..n {
            f.extend([ue(0), (u64::from(i == 0), 1)]);
        }
        f.extend([(1, 1), (0, 1), (0, 1), (0, 1), ue(0), se(2), (1, 1)]);
        slice(NalHeader::TRAIL_R, &f, &sps, &pps)
    };
    let s = with(3).unwrap();
    assert_eq!(s.short_term_set(&sps).unwrap().num_delta_pocs(), 3);
    assert!(with(5).is_err());
}

#[test]
fn a_dependent_segment_names_its_slices_picture_parameter_set() {
    let sps = sps();
    let mut f = pps_start(0, 0, (false, false));
    f[2] = (1, 1); // dependent_slice_segments_enabled_flag
    f.extend(pps_rest());
    let first_pps = pps(&f, &sps).unwrap();
    let mut f = pps_start(1, 0, (false, false));
    f[2] = (1, 1);
    f.extend(pps_rest());
    let other = pps(&f, &sps).unwrap();
    let mut f = vec![(1, 1), (0, 1), ue(0), ue(2)];
    f.extend(tail(0));
    f.push((1, 1));
    let nal = unit(NalHeader::IDR_W_RADL, &f);
    let first = parse_slice_header(&nal, &sps, &first_pps, None, &Limits::default()).unwrap();
    // A dependent segment at block 0 of a one-block picture (no address bits), naming `id`.
    let dependent = |id, pps: &Pps| {
        let nal = unit(
            NalHeader::IDR_W_RADL,
            &[(0, 1), (0, 1), ue(id), (1, 1), (1, 1)],
        );
        parse_slice_header(&nal, &sps, pps, Some(&first), &Limits::default())
    };
    assert!(dependent(0, &first_pps).is_ok());
    assert!(dependent(1, &other).is_err());
}
