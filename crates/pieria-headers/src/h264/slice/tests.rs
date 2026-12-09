use super::*;
use crate::h264::build::{PpsSpec, poc_type_0, poc_type_1, sps, sps_fields};
use crate::test_bits::{nal, se, ue};

/// Nal unit header bytes: a non-IDR slice with `nal_ref_idc` 2 or 0, and an IDR slice.
const REFERENCE: u8 = 0x41;
const NON_REFERENCE: u8 = 0x01;
const IDR_SLICE: u8 = 0x65;

fn slice(header: u8, fields: &[(u64, u32)], sps: &Sps, pps: &Pps) -> Result<SliceHeader, Error> {
    parse_slice_header(&nal(header, fields), sps, pps, &Limits::default())
}

/// Checks `result` was refused as invalid for the reason `why` names.
fn refused_for(result: Result<SliceHeader, Error>, why: &str) {
    match result {
        Err(Error::Invalid { what, .. }) => assert!(what.contains(why), "{what}, not {why}"),
        other => panic!("{other:?}, not refused for {why}"),
    }
}

/// A field-coded stream with picture order count type 1 (deltas sent), 16 frame numbers.
fn fields_type_1() -> Sps {
    sps(&sps_fields(
        77,
        &[],
        0,
        &poc_type_1(false, 0, 1, &[2]),
        Some(false),
    ))
}

#[test]
fn reads_a_field_p_slice_with_every_optional_part() {
    let s = fields_type_1();
    let spec = PpsSpec {
        cabac: true,
        bottom_field_pic_order: true,
        weighted_pred: true,
        deblocking: true,
        redundant: true,
        ..PpsSpec::default()
    };
    let p = spec.read(&s);
    let mut f = vec![ue(11), ue(5), ue(0), (9, 4), (1, 1), (1, 1)]; // a bottom field
    f.extend([se(-4), ue(3)]); // delta_pic_order_cnt[0] only, as it's a field; redundant 3
    f.extend([(1, 1), ue(2)]); // three references
    f.extend([(1, 1), ue(0), ue(31), ue(2), ue(1), ue(1), ue(0), ue(3)]);
    f.extend([ue(3), ue(1)]); // weight denominators
    f.extend([(1, 1), se(-128), se(127), (0, 1)]);
    f.extend([(0, 1), (1, 1), se(1), se(2), se(3), se(-4)]);
    f.extend([(0, 1), (0, 1)]);
    f.extend([
        (1, 1),
        ue(1),
        ue(0),
        ue(2),
        ue(5),
        ue(3),
        ue(1),
        ue(2),
        ue(4),
        ue(3),
    ]);
    f.extend([ue(5), ue(6), ue(1), ue(0)]); // memory management, ending with 0
    f.extend([ue(2), se(-3), ue(0), se(-6), se(6)]);
    let h = slice(REFERENCE, &f, &s, &p).unwrap();
    assert_eq!(
        (h.first_mb_in_slice, h.kind(), h.frame_num),
        (11, SliceKind::P, 9)
    );
    assert!(h.field_pic && h.bottom_field && h.num_ref_idx_active_override);
    assert_eq!((h.delta_pic_order_cnt, h.redundant_pic_cnt), ([-4, 0], 3));
    assert_eq!(h.num_ref_idx_l0_active_minus1, 2);
    use ListModification::{Add, LongTerm, Subtract};
    assert_eq!(h.modifications_l0, [Subtract(31), LongTerm(1), Add(0)]);
    let t = h.pred_weight_table.as_ref().unwrap();
    assert_eq!(
        (t.luma_log2_weight_denom, t.chroma_log2_weight_denom),
        (3, 1)
    );
    let weights: Vec<_> = t.l0.iter().map(|w| (w.luma, w.chroma)).collect();
    assert_eq!(
        weights,
        [
            (Some((-128, 127)), None),
            (None, Some([(1, 2), (3, -4)])),
            (None, None)
        ]
    );
    use Mmco::*;
    let ops = vec![
        UnmarkShortTerm(0),
        UnmarkLongTerm(5),
        ShortTermToLongTerm(1, 2),
        MaxLongTermFrameIdx(3),
        UnmarkAll,
        CurrentToLongTerm(1),
    ];
    assert_eq!(h.dec_ref_pic_marking, Some(RefPicMarking::Adaptive(ops)));
    assert!(h.resets_counts());
    assert_eq!((h.cabac_init_idc, h.slice_qp_delta), (2, -3));
    assert_eq!(
        (h.slice_alpha_c0_offset_div2, h.slice_beta_offset_div2),
        (-6, 6)
    );
    assert_eq!(slice_pps_id(&nal(REFERENCE, &f)), Ok(0));
}

#[test]
fn reads_a_b_slice_with_explicit_weights_for_both_lists() {
    let s = sps(&sps_fields(77, &[], 0, &poc_type_0(0), None));
    let p = PpsSpec {
        l1_minus1: 1,
        weighted_bipred_idc: 1,
        ..PpsSpec::default()
    }
    .read(&s);
    let mut f = vec![ue(0), ue(6), ue(0), (3, 4), (5, 4), (0, 1)]; // spatial direct prediction off
    f.extend([(0, 1), (0, 1), (0, 1)]); // defaults: one reference in list 0, two in list 1
    f.extend([ue(0), ue(0), (0, 1), (0, 1)]);
    f.extend([(1, 1), se(3), se(-3), (0, 1), (0, 1), (0, 1)]);
    f.push(se(0));
    let h = slice(NON_REFERENCE, &f, &s, &p).unwrap();
    assert_eq!((h.kind(), h.pic_order_cnt_lsb), (SliceKind::B, 5));
    assert_eq!(
        (
            h.num_ref_idx_l0_active_minus1,
            h.num_ref_idx_l1_active_minus1
        ),
        (0, 1)
    );
    let t = h.pred_weight_table.unwrap();
    assert_eq!((t.l0.len(), t.l1.len()), (1, 2));
    assert_eq!(t.l1[0].luma, Some((3, -3)));
    assert_eq!(h.dec_ref_pic_marking, None, "not a reference");
}

#[test]
fn counts_where_the_slice_data_starts_without_emulation_prevention() {
    // 16-bit frame numbers and order counts, both 0: the header's RBSP holds four zero bytes,
    // so its NAL unit carries an emulation prevention byte, which the count leaves out, as
    // VA-API's does.
    let s = sps(&sps_fields(66, &[], 12, &poc_type_0(12), None));
    let p = PpsSpec::default().read(&s);
    let f = [ue(0), ue(5), ue(0), (0, 16), (0, 16), (0, 1), (0, 1), se(0)];
    let unit = nal(NON_REFERENCE, &f);
    assert!(unit.windows(3).any(|w| w == [0, 0, 3]));
    let h = parse_slice_header(&unit, &s, &p, &Limits::default()).unwrap();
    assert_eq!(h.header_bits, 8 + 42);
}

#[test]
fn reads_idr_sp_and_si_slices_and_colour_planes() {
    // 4:4:4 as separate planes.
    let high = [ue(3), (1, 1), ue(0), ue(0), (0, 1), (0, 1)];
    let s = sps(&sps_fields(244, &high, 0, &poc_type_0(0), None));
    let p = PpsSpec::default().read(&s);
    let f = [
        ue(0),
        ue(7),
        ue(0),
        (2, 2),
        (0, 4),
        ue(65535),
        (0, 4),
        (1, 1),
        (0, 1),
        se(0),
    ];
    let h = slice(IDR_SLICE, &f, &s, &p).unwrap();
    assert!(h.idr);
    assert_eq!((h.colour_plane_id, h.idr_pic_id), (2, 65535));
    let marking = RefPicMarking::Idr {
        no_output_of_prior_pics: true,
        long_term_reference: false,
    };
    assert_eq!(h.dec_ref_pic_marking, Some(marking));
    let f = [
        ue(0),
        ue(7),
        ue(0),
        (3, 2),
        (0, 4),
        ue(0),
        (0, 4),
        (0, 2),
        se(0),
    ];
    refused_for(slice(IDR_SLICE, &f, &s, &p), "colour plane");
    // Extended profile's switching slices.
    let s = sps(&sps_fields(88, &[], 0, &poc_type_0(0), None));
    let p = PpsSpec::default().read(&s);
    let f = [
        ue(0),
        ue(3),
        ue(0),
        (1, 4),
        (0, 4),
        (0, 1),
        (0, 1),
        se(2),
        (1, 1),
        se(-26),
    ];
    let h = slice(NON_REFERENCE, &f, &s, &p).unwrap();
    assert_eq!(
        (h.kind(), h.sp_for_switch, h.slice_qs_delta),
        (SliceKind::Sp, true, -26)
    );
    let f = [ue(0), ue(4), ue(0), (1, 4), (0, 4), se(0), se(25)];
    let h = slice(NON_REFERENCE, &f, &s, &p).unwrap();
    assert_eq!(
        (h.kind(), h.sp_for_switch, h.slice_qs_delta),
        (SliceKind::Si, false, 25)
    );
}

#[test]
fn reads_the_slice_group_change_cycle_in_as_few_bits_as_it_needs() {
    // 12 map units growing by 2: cycles 0 to 6 in 3 bits.
    let s = sps(&sps_fields(66, &[], 0, &poc_type_0(0), None));
    let groups = vec![ue(1), ue(5), (0, 1), ue(1)];
    let p = PpsSpec {
        groups,
        ..PpsSpec::default()
    }
    .read(&s);
    let f = |cycle| [ue(0), ue(7), ue(0), (0, 4), (0, 4), se(0), (cycle, 3)];
    assert_eq!(
        slice(NON_REFERENCE, &f(6), &s, &p)
            .unwrap()
            .slice_group_change_cycle,
        6
    );
    refused_for(slice(NON_REFERENCE, &f(7), &s, &p), "change cycle");
}

#[test]
fn refuses_slices_that_break_the_rules() {
    let s = sps(&sps_fields(77, &[], 0, &poc_type_0(0), Some(true)));
    let p = PpsSpec::default().read(&s);
    let p_slice = |first: u64, refs: u64| {
        vec![
            ue(first),
            ue(0),
            ue(0),
            (1, 4),
            (0, 1),
            (0, 4),
            (1, 1),
            ue(refs),
            (0, 1),
            se(0),
        ]
    };
    assert!(slice(NON_REFERENCE, &p_slice(11, 15), &s, &p).is_ok());
    refused_for(
        slice(NON_REFERENCE, &p_slice(12, 0), &s, &p),
        "past its picture",
    );
    refused_for(
        slice(NON_REFERENCE, &p_slice(0, 16), &s, &p),
        "more references",
    );
    refused_for(slice(0x45, &p_slice(0, 0), &s, &p), "intra reference");
    refused_for(slice(0x14, &p_slice(0, 0), &s, &p), "type 1 or 5");
    let mut other = p.clone();
    other.pic_parameter_set_id = 1;
    refused_for(
        slice(NON_REFERENCE, &p_slice(0, 0), &s, &other),
        "other parameter sets",
    );
    let qp = [ue(0), ue(7), ue(0), (0, 4), (0, 1), (0, 4), se(26)];
    refused_for(slice(NON_REFERENCE, &qp, &s, &p), "slice QP");
    let mut many = vec![ue(0), ue(0), ue(0), (0, 4), (0, 1), (0, 4), (0, 1), (1, 1)];
    many.extend([ue(0), ue(0), ue(0), ue(0), ue(3), se(0)]);
    refused_for(
        slice(NON_REFERENCE, &many, &s, &p),
        "more list modifications",
    );
    let far = [
        ue(0),
        ue(0),
        ue(0),
        (0, 4),
        (0, 1),
        (0, 4),
        (0, 1),
        (1, 1),
        ue(0),
        ue(16),
        ue(3),
        se(0),
    ];
    refused_for(
        slice(NON_REFERENCE, &far, &s, &p),
        "picture number difference",
    );
    let ops = [
        ue(0),
        ue(7),
        ue(0),
        (0, 4),
        (0, 1),
        (0, 4),
        (1, 1),
        ue(7),
        se(0),
    ];
    refused_for(slice(REFERENCE, &ops, &s, &p), "operation past 6");
    assert!(
        slice_pps_id(&nal(NON_REFERENCE, &[ue(0), ue(10)])).is_err(),
        "slice type 10"
    );
}

#[test]
fn holds_memory_management_within_the_limits() {
    let s = sps(&sps_fields(66, &[], 0, &poc_type_0(0), None));
    let p = PpsSpec::default().read(&s);
    let mut f = vec![ue(0), ue(7), ue(0), (0, 4), (0, 4), (1, 1)];
    f.extend([ue(1), ue(0), ue(1), ue(1), ue(1), ue(2), ue(0), se(0)]);
    let tight = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    let unit = nal(REFERENCE, &f);
    assert!(matches!(
        parse_slice_header(&unit, &s, &p, &tight),
        Err(Error::TooLarge { .. })
    ));
    assert!(parse_slice_header(&unit, &s, &p, &Limits::default()).is_ok());
}

#[test]
fn bounds_memory_management_by_the_references_a_stream_may_have() {
    let s = sps(&sps_fields(66, &[], 0, &poc_type_0(0), None)); // 16 frame numbers
    let p = PpsSpec::default().read(&s);
    let with = |ops: &[(u64, u32)]| {
        let mut f = vec![ue(0), ue(7), ue(0), (0, 4), (0, 4), (1, 1)];
        f.extend(ops);
        f.extend([ue(0), se(0)]);
        slice(REFERENCE, &f, &s, &p)
    };
    let unmark = |count| [ue(1), ue(0)].repeat(count);
    assert!(with(&unmark(67)).is_ok());
    refused_for(with(&unmark(68)), "more memory management operations");
    refused_for(with(&[ue(1), ue(16)]), "difference past the largest");
    assert!(with(&[ue(1), ue(15)]).is_ok());
    refused_for(with(&[ue(2), ue(32)]), "long-term picture number past 31");
    refused_for(
        with(&[ue(3), ue(0), ue(16)]),
        "long-term frame index past 15",
    );
    refused_for(with(&[ue(4), ue(17)]), "long-term frame index past 15");
    refused_for(with(&[ue(6), ue(16)]), "long-term frame index past 15");
    assert!(with(&[ue(4), ue(16), ue(6), ue(15), ue(2), ue(31)]).is_ok());
    // A list modification naming a long-term picture past 31, likewise.
    let f = [
        ue(0),
        ue(5),
        ue(0),
        (1, 4),
        (0, 4),
        (0, 1),
        (1, 1),
        ue(2),
        ue(32),
        ue(3),
        se(0),
    ];
    refused_for(
        slice(NON_REFERENCE, &f, &s, &p),
        "long-term picture number past 31",
    );
}
