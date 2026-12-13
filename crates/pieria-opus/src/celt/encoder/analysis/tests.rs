use super::*;
use crate::celt::tf_decode;
use crate::range::RangeDecoder;

#[test]
fn an_attack_after_quiet_is_a_transient() {
    let len = 960 + OVERLAP;
    let steady: Vec<f32> = (0..len).map(|i| 3000.0 * (i as f32 * 0.07).sin()).collect();
    assert!(!transient([&steady, &steady], len, 2));
    let mut click = vec![10.0f32; len];
    for v in &mut click[700..760] {
        *v = 20_000.0;
    }
    assert!(transient([&click, &[]], len, 1));
}

#[test]
fn the_tf_changes_decode_as_coded() {
    for transient in [false, true] {
        for lm in 1..=3 {
            let mut tf_res = [0i32; BANDS];
            for (i, r) in tf_res.iter_mut().enumerate() {
                *r = i32::from(i % 3 == 1);
            }
            let mut enc = Encoder::new(100);
            enc.bit_logp(false, 1);
            tf_encode(&mut enc, BANDS, transient, &mut tf_res, lm, 0);
            let (frame, _) = enc.done();
            let mut rd = RangeDecoder::new(&frame);
            rd.bit_logp(1);
            assert_eq!(tf_decode(&mut rd, (0, BANDS), transient, lm), tf_res);
        }
    }
}

#[test]
fn equal_channels_are_coded_as_mid_and_side() {
    // Equal channels have no side at all; one channel alone costs as much either way and
    // the bias goes to coding the channels apart.
    let x: Vec<f32> = (0..960)
        .map(|i| ((i * 37) % 101) as f32 / 50.0 - 1.0)
        .collect();
    assert!(!dual_stereo([&x, &x], 3));
    assert!(dual_stereo([&x, &[0.0; 960][..]], 3));
}

#[test]
fn the_trim_follows_the_tilt() {
    let flat = [[0f32; BANDS]; 2];
    let mut falling = flat;
    for (i, e) in falling[0].iter_mut().enumerate() {
        *e = 10.0 - 2.0 * i as f32;
    }
    let x = [&[0f32; 960][..], &[0f32; 960][..]];
    assert_eq!(trim(x, &flat, BANDS, 3, 1), 5);
    assert!(trim(x, &falling, BANDS, 3, 1) > 5);
}
