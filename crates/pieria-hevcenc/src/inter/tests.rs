use super::*;
use crate::mvpred::Lists;
use crate::params::{Kind, Shape};
use pieria_core::Limits;

/// Sample (`x`, `y`) of the prediction by the filters `fx` and `fy` as 8.5.3.3.3.1 has it, in
/// wide numbers, from the samples `of` gives around it.
fn worded(of: impl Fn(i64, i64) -> i64, [fx, fy]: [usize; 2], depth: u32) -> i64 {
    let taps = |f: usize| LUMA_TAPS[f].map(i64::from);
    let across = |y: i64| {
        let sum: i64 = (0..8).map(|k| taps(fx)[k as usize] * of(k - 3, y)).sum();
        sum >> (depth - 8)
    };
    match (fx, fy) {
        (0, 0) => of(0, 0) << (14 - depth),
        (_, 0) => across(0),
        (0, _) => {
            let sum: i64 = (0..8).map(|k| taps(fy)[k as usize] * of(0, k - 3)).sum();
            sum >> (depth - 8)
        }
        _ => {
            (0..8)
                .map(|k| taps(fy)[k as usize] * across(k - 3))
                .sum::<i64>()
                >> 6
        }
    }
}

/// The samples that make the filters' sums the largest there are, or the smallest: a block
/// predicted from them, alone and with another, comes out as the specification has it.
fn largest_sums<T: Sample>(depth: u32) {
    let shape = Shape::new([64, 64], depth as u8, [25, 1], 0, &Limits::default()).unwrap();
    let lists = Lists {
        kind: Kind::P,
        order: 1,
        refs: [0; 2],
    };
    let most = (1i64 << depth) - 1;
    let at = [16usize, 16];
    let shown = |v: i64, shift: u32| ((v + (1 << (shift - 1))) >> shift).clamp(0, most) as u16;
    let mut fine: Vec<(Vec<i16>, i64)> = Vec::new();
    for fx in 0..4 {
        for fy in 0..4 {
            for flip in [false, true] {
                // The sign each sample has in the sum for the block's first.
                let sample = |dx: i64, dy: i64| {
                    let tap = |f: usize, d: i64| {
                        let k = usize::try_from(d + 3).ok();
                        k.and_then(|k| LUMA_TAPS[f].get(k))
                            .map_or(0, |&t| t.signum())
                    };
                    let up = tap(fx, dx) * tap(fy, dy) > 0;
                    if up != flip { most } else { 0 }
                };
                let mut strip = Strip::<T>::new(&shape);
                for y in 0..64 {
                    for (x, v) in strip.planes[0].line_mut(y + 1).iter_mut().enumerate() {
                        let dx = x as i64 - (crate::plane::PAD + at[0]) as i64;
                        *v = T::of(sample(dx, y as i64 - at[1] as i64) as i32);
                    }
                }
                let strips = [OnceLock::from(strip)];
                let from = From {
                    reference: Reference {
                        strips: &strips,
                        ctu_log2: 6,
                        lines: 64,
                        lists,
                    },
                    plane: 0,
                    depth,
                };
                let mut out = vec![0i16; 64];
                from.predict(
                    at,
                    [fx as i16, fy as i16],
                    [8, 8],
                    &mut Vec::new(),
                    &mut out,
                );
                let wanted = worded(sample, [fx, fy], depth);
                let mut alone = [0u16; 64];
                one(&out, depth, &mut alone);
                assert_eq!(alone[0], shown(wanted, 14 - depth), "{fx} {fy} {flip}");
                fine.push((out, wanted));
            }
        }
    }
    for (a, wide_a) in &fine {
        for (b, wide_b) in &fine {
            let mut both = [0u16; 64];
            two(a, b, depth, &mut both);
            assert_eq!(
                both[0],
                shown(wide_a + wide_b, 15 - depth),
                "{wide_a} {wide_b}"
            );
        }
    }
}

#[test]
fn the_largest_sums_come_out_right() {
    largest_sums::<u8>(8);
    largest_sums::<u16>(10);
}
