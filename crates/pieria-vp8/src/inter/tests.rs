use super::*;
use crate::craft::Rng;

/// A sample of a plane whose samples go on past its edges.
fn sample(view: &View<'_>, x: isize, y: isize) -> i32 {
    let x = x.clamp(0, view.stride as isize - 1) as usize;
    let y = y.clamp(0, view.height as isize - 1) as usize;
    i32::from(view.data[y * view.stride + x])
}

/// A sample of a block, as the specification words it: across first, on every line the filter down
/// needs.
fn worded(view: &View<'_>, from: From8, two: bool, x: isize, y: isize) -> u8 {
    let taps = if two { &TWO_TAPS } else { &SIX_TAPS };
    let clamped = |sum: i32| ((sum + 64) >> 7).clamp(0, 255);
    let across = |y: isize| {
        let at = |i: isize| sample(view, from.whole[0] + x + i, from.whole[1] + y);
        let taps = taps[from.part[0]].iter().zip(-2..);
        clamped(taps.map(|(&t, i)| i32::from(t) * at(i)).sum())
    };
    let down = taps[from.part[1]].iter().zip(-2..);
    clamped(down.map(|(&t, i)| i32::from(t) * across(y + i)).sum()) as u8
}

#[test]
fn blocks_anywhere_are_those_of_a_plane_that_goes_on_past_its_edges() {
    let mut rng = Rng::new(5);
    let (stride, height) = (48, 32);
    let data: Vec<u8> = (0..stride * height)
        .map(|_| if rng.percent(50) { 255 * rng.below(2) } else { rng.below(256) } as u8)
        .collect();
    let view = View {
        data: &data,
        stride,
        height,
    };
    for i in 0..if cfg!(miri) { 60 } else { 6000 } {
        let size = [4, 8, 16][i % 3];
        let from = From8 {
            whole: [rng.below(120) as isize - 40, rng.below(100) as isize - 40],
            part: [0; 2].map(|_| {
                if rng.percent(30) {
                    0
                } else {
                    rng.below(8) as usize
                }
            }),
        };
        let two = rng.percent(40);
        let mut plane = vec![9; 20 * 24];
        predict(
            &view,
            from,
            two,
            To {
                plane: &mut plane,
                at: 23,
                stride: 20,
                size: [size; 2],
            },
        );
        for y in 0..20 {
            for x in 0..20 {
                let inside = (3..3 + size).contains(&x) && (1..1 + size).contains(&y);
                let want = if inside {
                    worded(&view, from, two, x as isize - 3, y as isize - 1)
                } else {
                    9
                };
                assert_eq!(plane[y * 20 + x], want, "{from:?} {two} {size} at {x}, {y}");
            }
        }
    }
}

#[test]
fn a_block_far_outside_is_the_nearest_sample() {
    let data: Vec<u8> = (0..16 * 16).map(|i| i as u8).collect();
    let view = View {
        data: &data,
        stride: 16,
        height: 16,
    };
    for (whole, want) in [
        ([-9000, -9000], 0),
        ([9000, -9000], 15),
        ([-9000, 9000], 240),
        ([9000, 9000], 255),
    ] {
        let mut plane = [0; 256];
        let to = To {
            plane: &mut plane,
            at: 0,
            stride: 16,
            size: [16; 2],
        };
        predict(
            &view,
            From8 {
                whole,
                part: [3, 6],
            },
            false,
            to,
        );
        assert_eq!(plane, [want; 256]);
    }
}
