use super::*;
use crate::hevc::build::{Fields, SpsSpec, pps, pps_rest, pps_start};
use crate::test_bits::{se, ue};

/// A 1920x1080 picture: 30 by 17 coding tree blocks of 64x64.
fn hd() -> Sps {
    SpsSpec {
        size: (1920, 1080),
        ..SpsSpec::default()
    }
    .read()
    .unwrap()
}

/// A picture parameter set whose tile fields (after `tiles_enabled_flag` and the WPP flag) are
/// `tiles`.
fn with_tiles(tiles: &[(u64, u32)], wpp: bool) -> Fields {
    let mut f = pps_start(0, 0, (false, false));
    f.extend([(1, 1), (u64::from(wpp), 1)]);
    f.extend(tiles);
    f.extend([(1, 1), (0, 1), (0, 1), (0, 1), ue(0), (0, 1), (0, 1)]);
    f
}

#[test]
fn reads_a_plain_set() {
    let sps = hd();
    let mut f = pps_start(5, 2, (true, false));
    f.extend(pps_rest());
    let p = pps(&f, &sps).unwrap();
    assert_eq!(
        (p.pps_pic_parameter_set_id, p.num_extra_slice_header_bits),
        (5, 2)
    );
    assert!(p.weighted_pred && !p.weighted_bipred);
    assert!(p.pps_loop_filter_across_slices_enabled && p.tiles.is_none());
    assert_eq!(
        (p.deblocking, p.scaling_lists(&sps), p.range_extension),
        (None, None, None)
    );
    assert_eq!(picture_ids(&crate::hevc::build::unit(34, &f)), Ok((5, 0)));
}

#[test]
fn uniform_tiles_split_the_picture_evenly() {
    // Four columns and three rows: 30 blocks as 7, 8, 7, 8 (6-3), 17 as 5, 6, 6 (6-5).
    let p = pps(&with_tiles(&[ue(3), ue(2), (1, 1), (0, 1)], true), &hd()).unwrap();
    let t = p.tiles.unwrap();
    assert_eq!(t.column_widths(&hd()), [7, 8, 7, 8]);
    assert_eq!(t.row_heights(&hd()), [5, 6, 6]);
    assert!(!t.loop_filter_across_tiles_enabled && p.entropy_coding_sync_enabled);
}

#[test]
fn explicit_tiles_leave_the_rest_to_the_last() {
    let fields = [ue(2), ue(1), (0, 1), ue(9), ue(4), ue(6), (1, 1)];
    let p = pps(&with_tiles(&fields, false), &hd()).unwrap();
    let t = p.tiles.unwrap();
    assert_eq!(t.column_width_minus1, [9, 4]);
    assert_eq!(t.column_widths(&hd()), [10, 5, 15]);
    assert_eq!(t.row_heights(&hd()), [7, 10]);
}

#[test]
fn refuses_tiles_that_dont_fit() {
    let sps = hd();
    // Columns as wide as the picture, leaving nothing for the last.
    let fields = [ue(1), ue(0), (0, 1), ue(29), (1, 1)];
    assert!(pps(&with_tiles(&fields, false), &sps).is_err());
    // One tile, which tiles_enabled_flag doesn't allow.
    assert!(pps(&with_tiles(&[ue(0), ue(0), (1, 1), (1, 1)], false), &sps).is_err());
    // 21 columns: more than any level allows, in a picture 160 blocks wide.
    let wide = SpsSpec {
        size: (10240, 64),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    assert!(pps(&with_tiles(&[ue(19), ue(0), (1, 1), (1, 1)], false), &wide).is_ok());
    assert!(pps(&with_tiles(&[ue(20), ue(0), (1, 1), (1, 1)], false), &wide).is_err());
    // Two rows in a picture one block high.
    let low = SpsSpec::default().read().unwrap();
    assert!(pps(&with_tiles(&[ue(0), ue(1), (1, 1), (1, 1)], false), &low).is_err());
}

#[test]
fn reads_deblocking_and_the_range_extension() {
    let sps = SpsSpec {
        depths: (4, 4),
        ..SpsSpec::default()
    }
    .read()
    .unwrap();
    let mut f = pps_start(0, 0, (false, false));
    f.truncate(11); // up to transform_skip_enabled_flag
    f.extend([(1, 1), (0, 1), se(0), se(0), (0, 1), (0, 1), (0, 1), (0, 1)]);
    f.extend([
        (0, 1),
        (0, 1),
        (1, 1),
        (1, 1),
        (1, 1),
        (0, 1),
        se(-6),
        se(6),
    ]);
    f.extend([
        (0, 1),
        (0, 1),
        ue(1),
        (0, 1),
        (1, 1),
        (1, 1),
        (0, 1),
        (0, 1),
        (0, 1),
        (0, 4),
    ]);
    // Transform skip up to 8x8, chroma QP offsets at depth 1 in a list of two, and SAO
    // offset scales of 1 and 2 at 12 bits.
    f.extend([
        ue(1),
        (0, 1),
        (1, 1),
        ue(1),
        ue(1),
        se(-3),
        se(3),
        se(12),
        se(-12),
        ue(1),
        ue(2),
    ]);
    let p = pps(&f, &sps).unwrap();
    let d = p.deblocking.unwrap();
    assert!(d.deblocking_filter_override_enabled && !p.deblocking_filter_disabled());
    assert_eq!((d.pps_beta_offset_div2, d.pps_tc_offset_div2), (-6, 6));
    assert_eq!(p.log2_parallel_merge_level_minus2, 1);
    let e = p.range_extension.unwrap();
    assert_eq!(e.log2_max_transform_skip_block_size_minus2, 1);
    let list = e.chroma_qp_offset_list.unwrap();
    assert_eq!(
        (list.cb_qp_offset_list, list.cr_qp_offset_list),
        (vec![-3, 12], vec![3, -12])
    );
    assert_eq!(
        (e.log2_sao_offset_scale_luma, e.log2_sao_offset_scale_chroma),
        (1, 2)
    );
}

#[test]
fn refuses_values_out_of_range() {
    let sps = hd();
    let set = |edit: &dyn Fn(&mut Fields)| {
        let mut f = pps_start(0, 0, (false, false));
        f.extend(pps_rest());
        edit(&mut f);
        pps(&f, &sps)
    };
    assert!(set(&|_| {}).is_ok());
    assert!(set(&|f| f[0] = ue(64)).is_err(), "an ID past 63");
    assert!(set(&|f| f[1] = ue(1)).is_err(), "another sequence's");
    assert!(set(&|f| f[7] = ue(15)).is_err(), "16 references");
    assert!(set(&|f| f[9] = se(26)).is_err(), "QP 52");
    assert!(set(&|f| f[9] = se(-27)).is_err(), "QP −1 at 8 bits");
    assert!(set(&|f| f[14] = se(13)).is_err(), "a chroma offset of 13");
    assert!(
        set(&|f| f[25] = ue(5)).is_err(),
        "a merge level past the block"
    );
    // Scaling lists in a sequence with them off, and a screen content coding extension.
    assert!(set(&|f| f[23] = (1, 1)).is_err());
    let mut f = pps_start(0, 0, (false, false));
    f.extend(&pps_rest()[..8]);
    f.extend([(1, 1), (0, 1), (0, 1), (0, 1), (1, 1), (0, 4)]);
    assert!(pps(&f, &sps).is_err(), "screen content coding");
}
