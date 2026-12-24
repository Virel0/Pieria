//! The vector functions against their twins, on every block size, on random samples and on the
//! extremes the filters' sums reach.

use super::*;
use crate::craft::Random;

/// Every width and height a prediction block of either kind has.
const SIZES: [usize; 11] = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 8];

const EIGHT: [[i16; 8]; 3] = [
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];
const FOUR: [[i16; 4]; 4] = [
    [-2, 58, 10, -2],
    [-4, 54, 16, -2],
    [-6, 46, 28, -4],
    [-4, 36, 36, -4],
];

/// Numbers up to `most`: random ones, or its two ends in a random pattern.
fn numbers(r: &mut Random, n: usize, least: i32, most: i32) -> Vec<i32> {
    let ends = r.one_in(3);
    (0..n)
        .map(|_| match (ends, r.one_in(2)) {
            (true, true) => least,
            (true, false) => most,
            _ => least + r.below((most - least + 1) as u64) as i32,
        })
        .collect()
}

/// Runs `one` and `other` on the same room and compares what they leave, all of it.
fn same<T: Copy + PartialEq + std::fmt::Debug>(
    room: &[T],
    what: &str,
    one: impl FnOnce(&mut [T]),
    other: impl FnOnce(&mut [T]),
) {
    let (mut a, mut b) = (room.to_vec(), room.to_vec());
    one(&mut a);
    other(&mut b);
    assert!(a == b, "{what}");
}

fn filters<const N: usize>(r: &mut Random, taps: &[i16; N], [w, h]: [usize; 2]) {
    let stride = w + 7 + r.below(9) as usize;
    let at = r.below(4) as usize;
    let (wh, what) = ([w, h], format!("{w}x{h}, {taps:?}"));
    // The samples end with the last a filter reads.
    let across = at + stride * (h - 1) + w + N - 1;
    let down = at + stride * (h + N - 2) + w;
    let room = vec![-7i16; w * h + 5];
    let bytes = |r: &mut Random, n| -> Vec<u8> {
        let v = numbers(r, n, 0, 255);
        v.iter().map(|&v| v as u8).collect()
    };
    let data = &bytes(r, across);
    let src = Source { data, at, stride };
    same(
        &room,
        &what,
        |o| across_bytes(src, wh, taps, o),
        |o| interp::across(src, wh, taps, 0, o),
    );
    let data = &bytes(r, down);
    let src = Source { data, at, stride };
    same(
        &room,
        &what,
        |o| down_bytes(src, wh, taps, o),
        |o| interp::down(src, wh, taps, 0, o),
    );
    let words = |r: &mut Random, n| -> Vec<u16> {
        let v = numbers(r, n, 0, 1023);
        v.iter().map(|&v| v as u16).collect()
    };
    let data = words(r, across);
    let data = &data;
    let src = Source { data, at, stride };
    same(
        &room,
        &what,
        |o| across_words(src, wh, taps, 2, o),
        |o| interp::across(src, wh, taps, 2, o),
    );
    let data = &words(r, down);
    let src = Source { data, at, stride };
    same(
        &room,
        &what,
        |o| down_words(src, wh, taps, 2, o),
        |o| interp::down(src, wh, taps, 2, o),
    );
    let sums = numbers(r, down, -32768, 32767);
    let data: &Vec<i16> = &sums.iter().map(|&v| v as i16).collect();
    let src = Source { data, at, stride };
    same(
        &room,
        &what,
        |o| down_again(src, wh, taps, o),
        |o| interp::down_again(src, wh, taps, o),
    );
}

/// How many times each size is tried; fewer under Miri, which is slow.
const TIMES: usize = if cfg!(miri) { 1 } else { 12 };

#[test]
fn the_interpolation_filters_match_their_twins() {
    let mut r = Random(0x5EED_0001);
    for _ in 0..TIMES {
        for w in SIZES {
            let h = if cfg!(miri) {
                4
            } else {
                SIZES[r.below(10) as usize]
            };
            for taps in &EIGHT {
                filters(&mut r, taps, [w, h]);
            }
            for taps in &FOUR {
                filters(&mut r, taps, [w, h]);
            }
        }
    }
}

#[test]
fn a_filter_reads_nothing_past_its_last_sample() {
    // The block's last samples are the plane's: the vector function has to give the twin's
    // numbers from fewer samples than its registers take.
    let mut r = Random(0x5EED_0002);
    for w in [2, 4, 6, 8, 12] {
        filters(&mut r, &EIGHT[1], [w, 1]);
        filters(&mut r, &FOUR[2], [w, 1]);
    }
}

#[test]
fn a_transform_stage_matches_its_twin() {
    let mut r = Random(0x5EED_0003);
    let blocks = [
        (Kind::Dst, 4),
        (Kind::Dct, 4),
        (Kind::Dct, 8),
        (Kind::Dct, 16),
        (Kind::Dct, 32),
    ];
    for _ in 0..TIMES * 8 {
        for (kind, n) in blocks {
            if cfg!(miri) && n > 8 {
                continue;
            }
            let (used, columns) = (1 + r.below(n) as usize, 1 + r.below(n) as usize);
            let n = n as usize;
            let mut input: Vec<i16> = numbers(&mut r, n * n, -32768, 32767)
                .iter()
                .map(|&v| v as i16)
                .collect();
            // The lines past the last used are zero, as a stage is promised.
            input[used * n..].fill(0);
            for shift in [7, 10, 12] {
                let [mut a, mut b] = [0, 1].map(|_| vec![0i16; n * n]);
                stage(kind, &input, n, [used, columns], shift, &mut a);
                twin::run(kind, &input, n, [used, columns], shift, &mut b);
                let lines = columns * n;
                assert_eq!(a[..lines], b[..lines], "{kind:?} {n}, {used} lines");
            }
        }
    }
}
