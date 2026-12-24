use pieria_core::Limits;

use super::warp::{setup_shear, warp_estimation};
use super::*;
use crate::craft::test_frame;
use crate::mvpred::WarpSamples;
use crate::plane::Plane;

fn ramp(w: usize, h: usize) -> Plane {
    let mut plane = Plane::new(w, h, 0, &Limits::default()).unwrap();
    for y in 0..h {
        for (x, s) in plane.row_mut(0, y, w).iter_mut().enumerate() {
            *s = (10 * y + x) as u16;
        }
    }
    plane
}

fn geometry(x: usize, y: usize, w: usize, h: usize) -> Geometry {
    Geometry {
        x,
        y,
        w,
        h,
        sub_x: 0,
        sub_y: 0,
        last_x: 31,
        last_y: 31,
    }
}

#[test]
fn a_whole_sample_vector_copies_the_reference() {
    test_frame(|f| {
        let reference = ramp(32, 32);
        let rounding = Rounding::new(false);
        let g = geometry(8, 8, 8, 4);
        // Three samples down and two to the right, in eighths of a sample.
        let at = f.scale_mv(0, [64, 64], g.x, g.y, [24, 16]);
        let (mut work, mut pred) = (Vec::new(), vec![0; 32]);
        block_inter(&reference, &g, &at, [0, 0], rounding, &mut work, &mut pred);
        for (i, &p) in pred.iter().enumerate() {
            let (x, y) = (8 + 2 + i % 8, 8 + 3 + i / 8);
            assert_eq!(p, (10 * y + x) as i32, "sample {i}");
        }
    });
}

#[test]
fn half_a_sample_across_is_between_two_samples_on_a_ramp() {
    test_frame(|f| {
        let reference = ramp(32, 32);
        let g = geometry(8, 8, 8, 8);
        let at = f.scale_mv(0, [64, 64], g.x, g.y, [0, 4]);
        let (mut work, mut pred) = (Vec::new(), vec![0; 64]);
        // The bilinear filter: the mean of the two samples, which on a ramp rising by 1
        // a sample rounds up to the right one.
        block_inter(
            &reference,
            &g,
            &at,
            [3, 3],
            Rounding::new(false),
            &mut work,
            &mut pred,
        );
        assert_eq!(pred[0], 10 * 8 + 8 + 1);
        // A compound prediction keeps four more bits.
        block_inter(
            &reference,
            &g,
            &at,
            [3, 3],
            Rounding::new(true),
            &mut work,
            &mut pred,
        );
        assert_eq!(pred[0], (10 * 8 + 8) * 16 + 8);
    });
}

#[test]
fn a_vector_outside_the_reference_reads_its_edge() {
    test_frame(|f| {
        let reference = ramp(32, 32);
        let g = geometry(0, 0, 4, 4);
        let at = f.scale_mv(0, [64, 64], 0, 0, [-800, -800]);
        let (mut work, mut pred) = (Vec::new(), vec![0; 16]);
        block_inter(
            &reference,
            &g,
            &at,
            [0, 0],
            Rounding::new(false),
            &mut work,
            &mut pred,
        );
        assert_eq!(pred, vec![0; 16]);
    });
}

#[test]
fn narrow_blocks_take_the_four_tap_filters() {
    assert_eq!(filter_index(0, 4), 4);
    assert_eq!(filter_index(2, 4), 4);
    assert_eq!(filter_index(1, 2), 5);
    assert_eq!(filter_index(3, 4), 3);
    assert_eq!(filter_index(2, 8), 2);
}

#[test]
fn the_identity_model_has_no_shear_and_a_steep_one_is_refused() {
    let identity = [0, 0, 1 << 16, 0, 0, 1 << 16];
    let shear = setup_shear(&identity).unwrap();
    assert_eq!(
        format!("{shear:?}"),
        "Shear { alpha: 0, beta: 0, gamma: 0, delta: 0 }"
    );
    // 4 |alpha| + 7 |beta| must stay below one: a quarter more across is too much.
    assert!(setup_shear(&[0, 0, (1 << 16) + (1 << 14), 0, 0, 1 << 16]).is_none());
    assert!(setup_shear(&[0, 0, (1 << 16) + 4096, 0, 0, 1 << 16]).is_some());
}

#[test]
fn neighbours_moving_as_the_block_does_fit_a_translation() {
    test_frame(|f| {
        let mut b = crate::block::Block::plain(f, 4, 4, crate::consts::block::B8X8);
        b.mv[0] = [16, -24];
        // Two neighbours with the block's own vector: their centres, and where they go.
        let mut samples = WarpSamples::default();
        samples.cand[0] = [80, 120, 96, 96];
        samples.cand[1] = [120, 80, 136, 56];
        samples.count = 2;
        let params = warp_estimation(&b, &samples).unwrap();
        // The fit leans a little towards no motion (the constants added to each sum), so the
        // matrix is the identity to within a thousandth, with nothing off its diagonal.
        assert!((params[2] - (1 << 16)).abs() < 64 && (params[5] - (1 << 16)).abs() < 64);
        assert_eq!((params[3], params[4]), (0, 0));
        // The translation carries the block's centre by about its vector: 2 down, 3 left.
        assert!((params[0] - (-3 << 16)).abs() < 4096, "{}", params[0]);
        assert!((params[1] - (2 << 16)).abs() < 4096, "{}", params[1]);
    });
}

#[test]
fn the_rounding_of_two_predictions_leaves_four_bits_to_the_blend() {
    let (single, compound) = (Rounding::new(false), Rounding::new(true));
    assert_eq!((single.round0, single.round1, single.post), (3, 11, 0));
    assert_eq!((compound.round0, compound.round1, compound.post), (3, 7, 4));
}

#[test]
fn a_block_at_the_reference_s_edge_reads_nothing_past_it() {
    // The plane goes on to the next 64 samples: what it holds past the reference's last column
    // and row, 40 and 36, is the most there is, and in none of the samples up to them.
    let (last_x, last_y) = (40, 36);
    let mut reference = ramp(64, 64);
    for (i, s) in reference.data.iter_mut().enumerate() {
        if i % 64 > last_x || i / 64 > last_y {
            *s = 1023;
        }
    }
    let g = Geometry {
        last_x,
        last_y,
        ..geometry(0, 0, 8, 8)
    };
    let (mut work, mut pred) = (Vec::new(), vec![0; 64]);
    for across in 20..44 {
        for down in 20..40 {
            // Half a sample on, through the filter of eight taps.
            let [start_x, start_y] = [across, down].map(|at| (at << 10) + 512 + 32);
            let at = Scaled {
                start_x,
                start_y,
                step_x: 1024,
                step_y: 1024,
            };
            block_inter(
                &reference,
                &g,
                &at,
                [2, 2],
                Rounding::new(true),
                &mut work,
                &mut pred,
            );
        }
    }
}

#[test]
fn the_mean_of_two_predictions_is_exact_to_the_ends_of_their_range() {
    // Every prediction a compound's filters give at 10 bits (`BIAS`), each with one from
    // elsewhere in that range, by equal weights and by others.
    let exact: Vec<i32> = (-20_588..=36_955).step_by(9).chain([36_955]).collect();
    let rounding = Rounding::new(true);
    let less = |v: &[i32]| -> Vec<i16> { v.iter().map(|&v| (v - BIAS) as i16).collect() };
    let n = exact.len();
    let call = InterCall {
        plane: 0,
        x: 0,
        y: 0,
        w: n,
        h: 1,
        cand_row: 0,
        cand_col: 0,
    };
    for turn in [0, 1, n / 3, n / 2, n - 1] {
        let mut other = exact.clone();
        other.rotate_left(turn);
        for [fwd, back] in [[8, 8], [9, 7], [3, 13], [12, 4]] {
            let mut to: Picture = Picture::new(n, 1, 10, true, &Limits::default()).unwrap();
            let preds = [less(&exact), less(&other)];
            put_pair(
                &mut to,
                &call,
                [&preds[0], &preds[1]],
                [fwd, back],
                rounding,
            );
            for ((&got, &a), &b) in to.planes[0].row(0, 0, n).iter().zip(&exact).zip(&other) {
                let want = ((fwd * a + back * b + 128) >> 8).clamp(0, 1023);
                assert_eq!(i32::from(got), want, "{fwd} of {a} and {back} of {b}");
            }
        }
    }
}
