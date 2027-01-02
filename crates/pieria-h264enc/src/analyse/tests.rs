use super::*;
use crate::intra::Edges;
use crate::mb::{AHEAD, BOTH, PAST, Split};
use crate::mvpred::Motion;
use crate::plane::{Strip, strip_of};

/// A macroblock's samples by a formula of plane, column and row.
fn samples(of: impl Fn(usize, usize, usize) -> u8) -> Samples {
    let chroma = |p| std::array::from_fn(|y| std::array::from_fn(|x| of(p, x, y)));
    Samples {
        y: std::array::from_fn(|y| std::array::from_fn(|x| of(0, x, y))),
        c: [chroma(1), chroma(2)],
    }
}

/// Nothing around a macroblock but, if `value` is given, flat samples of it on every side.
fn near(value: Option<u8>) -> Near {
    let there = value.is_some();
    let (v, edges) = (
        value.unwrap_or(0),
        Edges {
            left: there,
            top: there,
            top_right: there,
            top_left: there,
        },
    );
    let chroma = Around {
        top: [v; 8],
        left: [v; 8],
        corner: v,
        edges,
    };
    Near {
        luma: Around {
            top: [v; 16],
            left: [v; 16],
            corner: v,
            edges,
        },
        above_right: [v; 8],
        chroma: [chroma; 2],
        motion: [mvpred::Around::default(); 2],
        still: 0,
        seen: [[0; 2]; 2],
        direct: [None; 2],
        left_modes: [if there { 2 } else { NO_MODE }; 4],
        above_modes: [if there { 2 } else { NO_MODE }; 4],
    }
}

#[test]
fn noise_at_the_finest_quantiser_goes_raw_and_flat_goes_whole() {
    let noise = samples(|p, x, y| ((p * 77 + x * 151 + y * 211) ^ (x * y * 37)) as u8);
    let mut levels = vec![5];
    let coded = Analyst::new(0).code(&noise, &near(None), None, &mut levels);
    assert_eq!((coded.mb.kind, levels.len()), (Kind::IPcm, 385));
    assert_eq!(coded.samples.y, noise.y);
    assert_eq!(
        (levels[1], levels[384]),
        (i16::from(noise.y[0][0]), i16::from(noise.c[1][7][7]))
    );

    let flat = samples(|_, _, _| 90);
    levels.clear();
    let coded = Analyst::new(30).code(&flat, &near(Some(90)), None, &mut levels);
    assert_eq!((coded.mb.kind, coded.mb.cbp), (Kind::I16x16, 0));
    assert!(levels.is_empty() && coded.samples.y == flat.y);
}

#[test]
fn a_predicted_macroblock_is_skipped_moved_or_split_as_its_parts_move() {
    // A reference picture of 6 × 3 macroblocks, and the middle of it moved.
    let reference = |x: isize, y: isize| {
        let (x, y) = (x as f64, y as f64);
        (128.0 + 55.0 * (x / 3.1 + y / 9.0).sin() + 60.0 * (y / 3.7 - x / 8.0).cos()) as u8
    };
    let luma = |p, x, y| if p > 0 { 100 } else { reference(x as isize, y) };
    let strips: Vec<Strip> = (0..3).map(|row| strip_of(6, row, luma)).collect();
    let window = Window::new((-32, 76), 3, |row| strips.get(row));
    let from = From {
        windows: [&window; 2],
        lists: PAST,
        x: 32,
        y: 16,
        width: 96,
    };
    let coded = |by: &dyn Fn(usize, usize) -> (isize, isize)| {
        let moved = samples(|p, x, y| {
            if p > 0 {
                return 100;
            }
            let (dx, dy) = by(x, y);
            reference(32 + x as isize + dx, 16 + y as isize + dy)
        });
        let mut near = near(Some(0));
        near.motion[0].left = [Motion::Moves([0, 0]); 2];
        Analyst::new(24).code(&moved, &near, Some(&from), &mut Vec::new())
    };
    assert_eq!(coded(&|_, _| (0, 0)).mb.kind, Kind::Skip);
    let whole = coded(&|_, _| (3, -2)).mb;
    assert_eq!(
        (whole.kind, whole.mv[0]),
        (Kind::Inter(Split::Whole), [[12, -8]; 4])
    );
    let rows = coded(&|_, y| if y < 8 { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(rows.kind, Kind::Inter(Split::Rows));
    assert_eq!(rows.mv[0], [[12, 0], [12, 0], [-12, 4], [-12, 4]]);
    let columns = coded(&|x, _| if x < 8 { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(columns.kind, Kind::Inter(Split::Columns));
    let quarters = coded(&|x, y| if (x < 8) == (y < 8) { (3, 0) } else { (-3, 1) }).mb;
    assert_eq!(quarters.kind, Kind::Inter(Split::Quarters));
    // What no vector gives is coded from the samples beside it.
    let flat = samples(|p, _, _| if p > 0 { 100 } else { 0 });
    let coded = Analyst::new(24).code(&flat, &near(Some(0)), Some(&from), &mut Vec::new());
    assert!(coded.mb.kind.intra());
}

#[test]
fn a_b_picture_takes_the_past_the_future_or_the_mean_of_both() {
    // Two pictures of the same waves, one darker and one brighter, and macroblocks made of them.
    let wave = |x: isize, y: isize, by: i16| {
        let (x, y) = (x as f64, y as f64);
        let v = 128.0 + 50.0 * (x / 3.1 + y / 9.0).sin() + 50.0 * (y / 3.7 - x / 8.0).cos();
        (v as i16 + by) as u8
    };
    let strips = |by: i16| -> Vec<Strip> {
        let of = move |p, x, y| if p > 0 { 100 } else { wave(x as isize, y, by) };
        (0..3).map(|row| strip_of(6, row, of)).collect()
    };
    let (past, ahead) = (strips(-15), strips(15));
    let [past, ahead] = [&past, &ahead].map(|s| Window::new((-32, 76), 3, |row| s.get(row)));
    let from = From {
        windows: [&past, &ahead],
        lists: BOTH,
        x: 32,
        y: 16,
        width: 96,
    };
    let beside = |beside, of: &dyn Fn(isize, isize) -> u8| {
        let block = samples(|p, x, y| {
            let at = (32 + x as isize, 16 + y as isize);
            if p > 0 { 100 } else { of(at.0, at.1) }
        });
        // Neighbours that move otherwise, so that direct prediction is no use.
        let mut near = near(Some(0));
        for motion in &mut near.motion {
            motion.left = [Motion::Moves([60, 40]); 2];
        }
        near.direct = beside;
        Analyst::new(24).code(&block, &near, Some(&from), &mut Vec::new())
    };
    let coded = |of: &dyn Fn(isize, isize) -> u8| beside([None; 2], of);
    let first = coded(&|x, y| wave(x + 2, y, -15)).mb;
    assert_eq!(
        (first.kind, first.lists[0]),
        (Kind::Inter(Split::Whole), PAST)
    );
    assert_eq!(first.mv[0], [[8, 0]; 4]);
    let second = coded(&|x, y| wave(x, y - 3, 15)).mb;
    assert_eq!((second.lists[0], second.mv[1]), (AHEAD, [[0, -12]; 4]));
    let both = coded(&|x, y| wave(x + 1, y + 1, 0)).mb;
    assert_eq!(
        (both.kind, both.lists[0]),
        (Kind::Inter(Split::Whole), BOTH)
    );
    // A quarter off in one is made up for by a quarter the other way in the other.
    let vectors = both.mv.iter().flatten().flatten();
    assert!(vectors.clone().all(|v| v.abs_diff(4) <= 1), "{:?}", both.mv);
    // Unless it costs no more than it does beside, and that was found by searches.
    let of = |x, y| wave(x + 1, y + 1, 0);
    let dear = Some(1 << 20);
    let kinds = [[dear; 2], [dear, None], [Some(1); 2]].map(|d| beside(d, &of).mb.kind);
    let whole = Kind::Inter(Split::Whole);
    assert_eq!(kinds, [Kind::Direct, whole, whole]);
}

#[test]
fn stripes_that_are_new_in_a_p_picture_go_on_from_the_samples_beside_them_by_eights() {
    let stripes = |x: isize, y: isize| if (x - y).rem_euclid(8) < 4 { 40 } else { 200 };
    let strips: Vec<Strip> = (0..3).map(|row| strip_of(6, row, |_, _, _| 100)).collect();
    let window = Window::new((-32, 76), 3, |row| strips.get(row));
    let from = From {
        windows: [&window; 2],
        lists: PAST,
        x: 32,
        y: 16,
        width: 96,
    };
    let new = samples(|p, x, y| {
        if p > 0 {
            100
        } else {
            stripes(x as isize, y as isize)
        }
    });
    let mut near = near(Some(100));
    near.luma.top = std::array::from_fn(|x| stripes(x as isize, -1));
    near.luma.left = std::array::from_fn(|y| stripes(-1, y as isize));
    near.luma.corner = stripes(-1, -1);
    near.above_right = std::array::from_fn(|x| stripes(16 + x as isize, -1));
    let coded = |qp| Analyst::new(qp).code(&new, &near, Some(&from), &mut Vec::new());
    let mb = coded(30).mb;
    assert_eq!((mb.kind, mb.transform_8x8), (Kind::INxN, true));
    // Their levels take too many bits for the coarsest quantiser.
    assert_ne!(coded(51).mb.kind, Kind::INxN);
}

#[test]
fn small_levels_of_inter_blocks_are_kept_but_at_the_coarsest_quantiser() {
    // The least first coefficient that gives a level.
    let least = |quant: &Quant| {
        let some = |&w: &i16| {
            let mut block = [0; 16];
            block[0] = w;
            quant.levels_4x4(&block)[0] > 0
        };
        (1..i16::MAX).find(some).unwrap()
    };
    let both = |steps| {
        let analyst = Analyst::new(steps);
        (least(&analyst.intra), least(&analyst.inter))
    };
    for steps in [0, 30, 50] {
        let (intra, inter) = both(steps);
        assert_eq!(intra, inter, "{steps}");
    }
    for steps in [51, 60] {
        // Five sixths of a step for two thirds.
        let (intra, inter) = both(steps);
        assert!(
            (4 * inter - 5 * intra).abs() <= 8,
            "{steps}: {intra} {inter}"
        );
    }
}

#[test]
fn levels_told_light_take_under_half_the_raw_bits() {
    let mut s = 0x9E37_79B9u32;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    };
    let (mut told, mut heavy) = (0, 0);
    for round in 0..4000 {
        // Blocks of 16 and a short one, few levels or many, small or large.
        let count = 16 * (next() % 25) as usize + [0, 4, 8][(next() % 3) as usize];
        let (one_in, most) = (
            1 + next() % 8,
            1 + (next() % [1, 2, 6, 40][round % 4]) as i16,
        );
        let levels: Vec<i16> = (0..count)
            .map(|_| match next() % one_in {
                0 => (next() % (2 * most as u32 + 1)) as i16 - most,
                _ => 0,
            })
            .collect();
        let sizes: u32 = levels.iter().map(|l| u32::from(l.unsigned_abs())).sum();
        let bits = level_bits(&levels, 16);
        if light(levels.len(), sizes) {
            assert!(bits < RAW_BITS / 2, "{bits} bits of {levels:?}");
            told += 1;
        }
        heavy += usize::from(bits >= RAW_BITS / 2);
    }
    // Both kinds came up, and the bound isn't so loose that it tells nothing.
    assert!(told > 1000 && heavy > 100, "{told} {heavy}");
}
