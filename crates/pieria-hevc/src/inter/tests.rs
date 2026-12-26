//! Interpolation and weighting against the formulas of 8.5.3.3.3 and 8.5.3.3.4.

use pieria_core::Limits;

use super::*;

fn plane(w: usize, h: usize, f: impl Fn(usize, usize) -> u16) -> Plane {
    let mut p = Plane::new(w, h, 0, &Limits::default()).unwrap();
    for y in 0..h {
        for x in 0..w {
            p.set(x, y, f(x, y));
        }
    }
    p
}

fn run(
    src: &Plane,
    x: i32,
    y: i32,
    fx: Option<&[i32; 8]>,
    fy: Option<&[i32; 8]>,
    depth: u32,
) -> (Vec<i16>, bool) {
    let f = Fetch {
        x,
        y,
        w: 4,
        h: 4,
        fx: fx.map(Taps::of),
        fy: fy.map(Taps::of),
    };
    let mut out = vec![0; 16];
    let mut rows = vec![0; 4 * 11];
    let view = View {
        samples: src.samples.part(),
        width: src.width,
        height: src.height,
    };
    let outside = interpolate(
        view,
        &f,
        depth,
        &mut out,
        &mut rows,
        &mut Samples::default(),
    );
    (out, outside)
}

#[test]
fn whole_sample_positions_shift_the_samples_to_14_bits() {
    let src = plane(16, 16, |x, y| (x * 3 + y * 5) as u16);
    let (out, outside) = run(&src, 5, 6, None, None, 8);
    assert!(!outside);
    assert_eq!(out[0], ((5 * 3 + 6 * 5) << 6) as i16);
    assert_eq!(out[4 + 2], ((7 * 3 + 7 * 5) << 6) as i16);
    // At 10 bits the shift is 4.
    let (out, _) = run(&src, 5, 6, None, None, 10);
    assert_eq!(out[0], ((5 * 3 + 6 * 5) << 4) as i16);
}

#[test]
fn fractional_positions_follow_the_filters() {
    let src = plane(24, 24, |x, y| ((x * x + 7 * y) % 256) as u16);
    let at = |x: i32, y: i32| i32::from(src.get(x as usize, y as usize));
    // Horizontal only, at 8 bits: the sum as it is (shift1 is 0).
    let (out, _) = run(&src, 8, 9, Some(&LUMA[1]), None, 8);
    let want: i32 = (0..8).map(|i| LUMA[1][i as usize] * at(8 + i - 3, 9)).sum();
    assert_eq!(i32::from(out[0]), want);
    // Vertical only.
    let (out, _) = run(&src, 8, 9, None, Some(&LUMA[2]), 8);
    let want: i32 = (0..8).map(|i| LUMA[2][i as usize] * at(8, 9 + i - 3)).sum();
    assert_eq!(i32::from(out[0]), want);
    // Both: lines filtered across first, then down, shifted by 6.
    let (out, _) = run(&src, 8, 9, Some(&LUMA[3]), Some(&LUMA[1]), 8);
    let line = |y: i32| -> i32 { (0..8).map(|i| LUMA[3][i as usize] * at(8 + i - 3, y)).sum() };
    let want: i32 = (0..8).map(|i| LUMA[1][i as usize] * line(9 + i - 3)).sum();
    assert_eq!(i32::from(out[0]), want >> 6);
    // At 10 bits the first stage shifts by 2.
    let (out, _) = run(&src, 8, 9, Some(&LUMA[1]), None, 10);
    let want: i32 = (0..8).map(|i| LUMA[1][i as usize] * at(8 + i - 3, 9)).sum();
    assert_eq!(i32::from(out[0]), want >> 2);
    // Every filter sums to 64, so a flat picture stays flat.
    assert!(
        LUMA.iter()
            .chain(&CHROMA)
            .all(|f| f.iter().sum::<i32>() == 64)
    );
    // Chroma's eighth positions mirror each other (table 8-12).
    for i in 1..8 {
        let mut mirrored = CHROMA[8 - i];
        mirrored[2..6].reverse();
        assert_eq!(CHROMA[i], mirrored);
    }
}

#[test]
fn samples_outside_the_picture_are_its_nearest() {
    let src = plane(8, 8, |x, y| (10 * y + x) as u16);
    let (out, outside) = run(&src, -6, -2, None, None, 8);
    assert!(outside);
    // Line 0 and 1 of the block are above the picture: its first line; columns left of it,
    // its first column.
    assert_eq!(out[0], 0);
    assert_eq!(out[3 * 4 + 3], (10 << 6) as i16);
    let (out, outside) = run(&src, 6, 6, None, None, 8);
    assert!(outside);
    assert_eq!(out[3 * 4 + 3], (77 << 6) as i16);
    // A filter reading past the edge counts as outside too, the block itself inside.
    let (_, outside) = run(&src, 2, 2, Some(&LUMA[2]), None, 8);
    assert!(outside);
}

#[test]
fn explicit_weights_follow_7_4_7_3() {
    use pieria_headers::hevc::{PredWeight, PredWeightTable};
    let table = PredWeightTable {
        luma_log2_weight_denom: 5,
        delta_chroma_log2_weight_denom: -2,
        l0: vec![
            PredWeight {
                luma: Some((10, -3)),
                chroma: Some([(4, 20), (-2, -30)]),
            },
            PredWeight::default(),
        ],
        l1: vec![PredWeight::default()],
    };
    let w = Weights::new(&table, 10);
    assert_eq!(w.log2_denom, [5, 3]);
    // Luma: 2^5 + 10, the offset scaled to 10 bits.
    assert_eq!(w.of(0, 0, 0), (42, -12));
    // Chroma: 2^3 + delta; the offset 128 + delta − ((128 * weight) >> 3), clipped, scaled.
    assert_eq!(w.of(0, 0, 1), (12, (128 + 20 - ((128 * 12) >> 3)) << 2));
    assert_eq!(w.of(0, 0, 2), (6, (128 - 30 - ((128 * 6) >> 3)) << 2));
    // An entry that sends nothing weighs 1: 2^denom, no offset.
    assert_eq!(w.of(0, 1, 0), (32, 0));
    assert_eq!(w.of(1, 0, 2), (8, 0));
    // The offset is clipped to −128..127 before it is scaled.
    let steep = PredWeightTable {
        luma_log2_weight_denom: 0,
        delta_chroma_log2_weight_denom: 0,
        l0: vec![PredWeight {
            luma: None,
            chroma: Some([(-1, 100), (3, -100)]),
        }],
        l1: Vec::new(),
    };
    let w = Weights::new(&steep, 8);
    assert_eq!((w.of(0, 0, 1), w.of(0, 0, 2)), ((0, 127), (4, -128)));
}

/// Every prediction the filters give, wrapped to 16 bits as they leave it, weighted each way:
/// the samples are those of the exact numbers.
fn weighs_exactly<S: Sample + Into<u16>>(bit_depth: u32) {
    let exact: Vec<i32> = (-16_880..=33_247).step_by(7).chain([33_247]).collect();
    let wrapped = |v: &[i32]| -> Vec<i16> { v.iter().map(|&v| v as i16).collect() };
    let most = (1 << bit_depth) - 1;
    let n = exact.len();
    for turn in [0, 1, n / 3, n / 2, n - 1] {
        let mut other = exact.clone();
        other.rotate_left(turn);
        let (p, q) = (wrapped(&exact), wrapped(&other));
        let check = |what: &str, put: &dyn Fn(Target<'_, S>), want: &dyn Fn(i32, i32) -> i32| {
            let mut data = vec![S::default(); n];
            put(Target {
                data: &mut data,
                at: 0,
                stride: n,
            });
            for ((&got, &p), &q) in data.iter().zip(&exact).zip(&other) {
                let want = want(p, q).clamp(0, most);
                assert_eq!(i32::from(got.into()), want, "{what} of {p} and {q}");
            }
        };
        let shift = 14 - bit_depth;
        check("one", &|to| put::one(to, &p, n, bit_depth), &|p, _| {
            (p + (1 << (shift - 1))) >> shift
        });
        check(
            "mean",
            &|to| put::mean(to, &p, &q, n, bit_depth),
            &|p, q| (p + q + (1 << shift)) >> (shift + 1),
        );
        for (w0, w1) in [(64, 64), (-128, 255), (255, 255), (1, -3)] {
            let (o0, o1, log2) = (-90, 127, shift + 6);
            check(
                "weighted",
                &|to| put::weighted(to, &p, n, bit_depth, log2, (w0, o0)),
                &|p, _| ((p * w0 + (1 << (log2 - 1))) >> log2) + o0,
            );
            let lists = [(w0, o0), (w1, o1)];
            check(
                "weighted mean",
                &|to| put::weighted_mean(to, &p, &q, n, bit_depth, Explicit { log2, lists }),
                &|p, q| (p * w0 + q * w1 + ((o0 + o1 + 1) << log2)) >> (log2 + 1),
            );
        }
    }
}

#[test]
fn predictions_past_16_bits_are_weighted_exactly() {
    weighs_exactly::<u8>(8);
    weighs_exactly::<u16>(10);
}

#[test]
fn half_a_sample_both_ways_reaches_white() {
    // Samples of 0 and the most where the filter's signs disagree and agree: the filters' sum
    // is the most there is, past 16 bits, and the sample it gives is white, not black.
    let up = |i: usize| LUMA[2][i % 8] > 0;
    for (depth, most) in [(8, 255), (10, 1023)] {
        let src = plane(16, 16, |x, y| if up(x) == up(y) { most } else { 0 });
        let (out, _) = run(&src, 3, 3, Some(&LUMA[2]), Some(&LUMA[2]), depth);
        let mut samples = [0u16; 1];
        let to = Target {
            data: &mut samples,
            at: 0,
            stride: 1,
        };
        put::one(to, &out[..1], 1, depth);
        assert_eq!(samples[0], most, "{depth} bits");
    }
}

#[test]
fn the_mean_of_whole_samples_is_that_of_their_predictions() {
    fn check<S: Sample>(bit_depth: u32) {
        let most = (1i32 << bit_depth) - 1;
        let samples = |by: i32| -> Vec<S> {
            (0..80 * 70)
                .map(|i| S::new([0, most, (i * by) & most][(i % 5).min(2) as usize]))
                .collect()
        };
        let (p, q) = (samples(37), samples(91));
        for [w, h] in [[2, 4], [4, 8], [6, 8], [12, 16], [24, 32], [64, 64]] {
            let from = [&p, &q].map(|data| Source {
                data,
                at: 83,
                stride: 80,
            });
            let mut predicted = [vec![0; w * h], vec![0; w * h]];
            for (from, out) in from.iter().zip(&mut predicted) {
                interp::block(*from, [w, h], [None, None], bit_depth, out, &mut []);
            }
            let (mut want, mut got) = (samples(3), samples(3));
            let to = |data| Target {
                data,
                at: 5,
                stride: 80,
            };
            put::mean(to(&mut want), &predicted[0], &predicted[1], w, bit_depth);
            put::of_samples(to(&mut got), from, [w, h]);
            for (i, (got, want)) in got.iter().zip(&want).enumerate() {
                let at = format!("{w} by {h} at {bit_depth} bits, sample {i}");
                assert_eq!(got.int(), want.int(), "{at}");
            }
        }
    }
    check::<u8>(8);
    check::<u16>(10);
}
