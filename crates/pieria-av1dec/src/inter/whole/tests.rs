//! Blocks taken as they are against the prediction through the filters.

use pieria_core::Limits;

use super::super::{Rounding, Work, predict_block};
use super::*;
use crate::plane::Plane;

#[test]
fn a_block_is_taken_whole_where_its_prediction_is_the_reference_s_samples() {
    let mut reference = Plane::new(64, 64, 0, &Limits::default()).unwrap();
    for (i, s) in reference.data.iter_mut().enumerate() {
        *s = (i * 7919 % 1021) as u16;
    }
    // The picture ends before the samples held do.
    let (last_x, last_y) = (49, 41);
    let mut taken = 0;
    for start_x in -3..52i64 {
        for start_y in -3..44i64 {
            for (w, h, part) in [
                (4, 4, [0, 0]),
                (8, 16, [0, 0]),
                (4, 8, [64, 0]),
                (2, 2, [0, 512]),
            ] {
                let g = Geometry {
                    x: 0,
                    y: 0,
                    w,
                    h,
                    sub_x: 0,
                    sub_y: 0,
                    last_x,
                    last_y,
                };
                let at = Scaled {
                    start_x: (start_x << 10) + part[0] + 32,
                    start_y: (start_y << 10) + part[1] + 32,
                    step_x: 1024,
                    step_y: 1024,
                };
                let inside = start_x >= 0
                    && start_y >= 0
                    && start_x as usize + w <= last_x + 1
                    && start_y as usize + h <= last_y + 1;
                let rows = whole(reference.lines(), &g, &at);
                assert_eq!(rows.is_some(), inside && part == [0, 0], "{g:?} {at:?}");
                if let Some(rows) = rows {
                    taken += 1;
                    let mut got = vec![0u16; w * h];
                    for (to, from) in got.chunks_mut(w).zip(rows) {
                        copy_row(to, from);
                    }
                    let mut want = vec![0; w * h];
                    let rounding = Rounding::new(false);
                    let mut work = Work::default();
                    predict_block(&reference, &g, &at, [0, 0], rounding, &mut work, &mut want);
                    assert!(
                        got.iter()
                            .zip(&want)
                            .all(|(&a, &b)| i32::from(a) == i32::from(b))
                    );
                }
                let scaled = Scaled { step_x: 1025, ..at };
                assert!(whole(reference.lines(), &g, &scaled).is_none());
            }
        }
    }
    assert!(taken > 1000, "{taken}");
}

#[test]
fn a_row_of_any_length_is_copied() {
    let from: Vec<u8> = (0..=255).collect();
    for len in [2, 4, 8, 12, 16, 32, 64, 128] {
        let mut to = vec![255; len];
        copy_row(&mut to, &from);
        assert_eq!(to, from[..len]);
    }
}

#[test]
fn the_mean_of_two_blocks_taken_whole_is_that_of_their_predictions() {
    let limits = Limits::default();
    let mut references = [0, 1].map(|_| Plane::new(64, 64, 0, &limits).unwrap());
    for (k, reference) in references.iter_mut().enumerate() {
        for (i, s) in reference.data.iter_mut().enumerate() {
            // Both ends of 10 bits often, side by side and one above the other.
            *s = match (i * (7919 + 2 * k) + k) % 5 {
                0 => 0,
                1 => 1023,
                _ => (i * (104_729 + 6 * k) % 1024) as u16,
            };
        }
    }
    let rounding = Rounding::new(true);
    for (w, h) in [(2, 2), (4, 8), (8, 4), (12, 3), (16, 16), (32, 8), (64, 64)] {
        for start in [0i64, 1, 7] {
            let g = Geometry {
                x: 0,
                y: 0,
                w,
                h,
                sub_x: 0,
                sub_y: 0,
                last_x: 63,
                last_y: 63,
            };
            let at = Scaled {
                start_x: (start.min(64 - w as i64) << 10) + 32,
                start_y: (start.min(64 - h as i64) << 10) + 32,
                step_x: 1024,
                step_y: 1024,
            };
            let mut work = Work::default();
            let preds = references.each_ref().map(|reference| {
                let mut pred = vec![0; w * h];
                predict_block(reference, &g, &at, [0, 0], rounding, &mut work, &mut pred);
                pred
            });
            let [first, second] = references
                .each_ref()
                .map(|reference| whole(reference.lines(), &g, &at).unwrap());
            let mut got = vec![0u16; w * h];
            for (to, (first, second)) in got.chunks_mut(w).zip(first.zip(second)) {
                mean_row(to, first, second);
            }
            // 7.11.3.1: `Round2( preds[ 0 ] + preds[ 1 ], 1 + InterPostRound )`, held to the
            // bit depth; each prediction here is less the bias.
            let bias = 2 * rounding.bias;
            let shift = 1 + rounding.post;
            for (i, &got) in got.iter().enumerate() {
                let sum = i32::from(preds[0][i]) + i32::from(preds[1][i]) + bias;
                let want = ((sum + (1 << (shift - 1))) >> shift).clamp(0, 1023);
                assert_eq!(i32::from(got), want, "{w}x{h} from {start}, sample {i}");
            }
        }
    }
}
