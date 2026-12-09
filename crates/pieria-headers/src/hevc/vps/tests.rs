use super::*;
use crate::hevc::build::{Fields, ptl, unit};
use crate::test_bits::ue;

/// A video parameter set of `sub_layers` + 1 sub-layers, buffering sent for the highest only,
/// two layer sets (the second holding layers 0 and 1 of a highest ID of 1), and `timing`.
fn vps(sub_layers: u64, timing: Option<Fields>) -> Vec<u8> {
    let mut f = vec![
        (3, 4),
        (1, 1),
        (1, 1),
        (0, 6),
        (sub_layers, 3),
        (1, 1),
        (0xFFFF, 16),
    ];
    f.extend(ptl(sub_layers));
    f.extend([(0, 1), ue(4), ue(2), ue(0), (1, 6), ue(1), (0b11, 2)]);
    match timing {
        Some(t) => {
            f.push((1, 1));
            f.extend(t);
        }
        None => f.push((0, 1)),
    }
    f.push((0, 1));
    unit(32, &f)
}

#[test]
fn reads_a_video_parameter_set() {
    let v = parse_video(&vps(1, None), &Limits::default()).unwrap();
    assert_eq!(
        (v.vps_video_parameter_set_id, v.vps_max_sub_layers_minus1),
        (3, 1)
    );
    assert_eq!(v.sub_layer_ordering.len(), 2);
    assert!(
        v.sub_layer_ordering
            .iter()
            .all(|o| o.max_num_reorder_pics == 2)
    );
    assert_eq!((v.vps_max_layer_id, v.vps_num_layer_sets_minus1), (1, 1));
    assert_eq!(v.layer_id_included, [0b11]);
    assert_eq!((v.timing, v.vps_extension), (None, false));
    assert_eq!(video_id(&vps(0, None)), Ok(3));
}

#[test]
fn reads_its_timing_and_hrds() {
    // 1/25 s ticks, a picture order count step of one tick, and two HRDs: layer set 0's with
    // common parameters (VCL only), and layer set 1's without.
    let mut t = vec![(1, 32), (25, 32), (1, 1), ue(0), ue(2)];
    t.extend([
        ue(0),
        (0, 1),
        (1, 1),
        (0, 1),
        (0, 4),
        (0, 4),
        (0, 5),
        (0, 5),
        (0, 5),
    ]);
    t.extend([(1, 1), ue(0), ue(0), ue(9), ue(9), (0, 1)]); // fixed rate, one schedule
    t.extend([ue(1), (0, 1), (0, 1), (0, 1), (1, 1)]); // no common parameters, low delay
    let v = parse_video(&vps(0, Some(t)), &Limits::default()).unwrap();
    let timing = v.timing.unwrap();
    assert_eq!(
        (timing.time_scale, timing.num_ticks_poc_diff_one_minus1),
        (25, Some(0))
    );
    assert_eq!(timing.hrds.len(), 2);
    assert!(timing.hrds[0].cprms_present && timing.hrds[0].hrd.vcl_hrd_parameters_present);
    assert_eq!(
        timing.hrds[0].hrd.sub_layers[0].vcl[0].bit_rate_value_minus1,
        9
    );
    assert!(timing.hrds[0].hrd.sub_layers[0].fixed_pic_rate_within_cvs);
    assert_eq!(timing.hrds[1].hrd_layer_set_idx, 1);
    assert!(!timing.hrds[1].cprms_present && timing.hrds[1].hrd.sub_layers[0].low_delay_hrd);
    // An HRD for layer set 2, which isn't there.
    let t = vec![
        (1, 32),
        (25, 32),
        (0, 1),
        ue(1),
        ue(2),
        (0, 1),
        (0, 1),
        (0, 1),
        (1, 1),
    ];
    assert!(parse_video(&vps(0, Some(t)), &Limits::default()).is_err());
}

#[test]
fn refuses_eight_sub_layers() {
    assert!(parse_video(&vps(7, None), &Limits::default()).is_err());
    assert!(parse_video(&vps(1, None)[..8], &Limits::default()).is_err());
}
