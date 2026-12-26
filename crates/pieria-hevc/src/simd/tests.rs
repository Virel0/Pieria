//! The vector functions against their twins, on every block size, on random samples and on the
//! extremes the filters' sums reach.

use super::*;
use crate::craft::Random;
use crate::deblock::edge::Edge;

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

/// How often a test of small blocks repeats, `most` rounds of [`TIMES`] or under Miri a tenth.
fn times(most: usize) -> usize {
    TIMES * if cfg!(miri) { most / 10 } else { most }
}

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

fn residuals<S: Sample + std::fmt::Debug>(r: &mut Random, depth: u32) {
    for n in [4, 8, 16, 32] {
        if cfg!(miri) && n > 16 {
            continue;
        }
        let (at, stride) = (r.below(4) as usize, n + r.below(9) as usize);
        // The last line ends with the block's last sample.
        let samples = numbers(r, at + stride * (n - 1) + n, 0, (1 << depth) - 1);
        let samples: Vec<S> = samples.into_iter().map(S::new).collect();
        let reach = [300, 32767][r.below(2) as usize];
        let residual = numbers(r, n * n, -reach - 1, reach);
        let residual: Vec<i16> = residual.iter().map(|&v| v as i16).collect();
        let [mut a, mut b] = [samples.clone(), samples];
        let [to_a, to_b] = [&mut a, &mut b].map(|data| Target { data, at, stride });
        add_block(to_a, &residual, n, depth);
        transform::add_block(to_b, &residual, n, depth);
        assert_eq!(a, b, "{n}, {depth} bits");
    }
}

#[test]
fn adding_a_residual_matches_its_twin() {
    let mut r = Random(0x5EED_0009);
    for _ in 0..TIMES * 4 {
        residuals::<u8>(&mut r, 8);
        residuals::<u16>(&mut r, 10);
    }
}

/// Samples of a picture `w` across, from `least` up to `most`: flat, with a step or a little
/// noise, or any at all, so that every way to filter an edge is taken.
fn picture<S: Sample>(r: &mut Random, w: usize, h: usize, most: i32) -> Vec<S> {
    let (level, step) = (r.below(most as u64 + 1) as i32, r.below(24) as i32 - 12);
    let noise = [0, 1, 3, 9, most][r.below(5) as usize];
    let numbers = numbers(r, w * h, -noise, noise);
    let place = |i: usize| i32::from((i % w) / 8 % 2 == 1) + i32::from(i / w / 8 % 2 == 1);
    let numbers = numbers.iter().enumerate();
    numbers
        .map(|(i, &n)| S::new((level + step * place(i) + n).clamp(0, most)))
        .collect()
}

fn edges<S: Sample + std::fmt::Debug>(r: &mut Random, most: i32) -> [usize; 3] {
    let (w, h) = (16 + r.below(5) as usize, 16);
    let data: Vec<S> = picture(r, w, h, most);
    let up = (most + 1) >> 8;
    let mut two = |most: u64| [0; 2].map(|_| r.below(most) as i16 * up as i16);
    let (beta, tc) = (two(65), two(25));
    let keep = [0; 2].map(|_| [r.one_in(4), r.one_in(4)]);
    let rules = Rules {
        beta,
        tc,
        keep,
        most: most as i16,
    };
    let mut ways = [0; 3];
    for edge in [Edge::Vertical, Edge::Horizontal] {
        // The last eight lines and columns, so that nothing past them is there.
        let to = Place {
            at: 8 * w + w - 4 - if edge == Edge::Vertical { 0 } else { 4 },
            stride: w,
            edge,
        };
        let (mut a, mut b) = (data.clone(), data.clone());
        let done = luma_edge(&mut a, to, &rules);
        assert_eq!(done, edge::luma(&mut b, to, &rules), "{edge:?} {rules:?}");
        assert_eq!(a, b, "{edge:?} {rules:?}");
        for way in done {
            ways[way.map_or(0, |strong| 1 + usize::from(strong))] += 1;
        }
        let (mut a, mut b) = (data.clone(), data.clone());
        chroma_edge(&mut a, to, tc[0], keep[0], most as i16);
        edge::chroma(&mut b, to, tc[0], keep[0], most as i16);
        assert_eq!(a, b, "chroma, {edge:?} {rules:?}");
    }
    ways
}

#[test]
fn deblocking_an_edge_matches_its_twin() {
    let mut r = Random(0x5EED_0004);
    let mut ways = [0; 3];
    for _ in 0..times(200) {
        for some in [edges::<u8>(&mut r, 255), edges::<u16>(&mut r, 1023)] {
            for (all, n) in ways.iter_mut().zip(some) {
                *all += n;
            }
        }
    }
    // Left alone, filtered normally and strongly.
    let least = if cfg!(miri) { 1 } else { 500 };
    assert!(ways.iter().all(|&n| n >= least), "{ways:?}");
}

fn angles<S: Sample + std::fmt::Debug, const N: usize>(r: &mut Random, most: i32) {
    let mut refs = [0u16; 97];
    for (to, v) in refs.iter_mut().zip(numbers(r, 97, 0, most)) {
        *to = v as u16;
    }
    for angle in -32..=32 {
        for swapped in [false, true] {
            let mut a = [[S::default(); N]; N];
            let mut b = a;
            fn whole<S, const N: usize>(block: &mut [[S; N]; N]) -> Target<'_, S> {
                Target {
                    data: block.as_flattened_mut(),
                    at: 0,
                    stride: N,
                }
            }
            angular::<S, N>(&refs, angle, swapped, whole(&mut a));
            intra::angular::<S, N>(&refs, angle, swapped, whole(&mut b));
            assert_eq!(a, b, "{N}, angle {angle}, {swapped}");
        }
    }
}

#[test]
fn angular_prediction_matches_its_twin() {
    let mut r = Random(0x5EED_0005);
    for _ in 0..TIMES {
        angles::<u8, 4>(&mut r, 255);
        angles::<u8, 8>(&mut r, 255);
        angles::<u16, 4>(&mut r, 1023);
        angles::<u16, 8>(&mut r, 1023);
        if !cfg!(miri) {
            angles::<u8, 16>(&mut r, 255);
            angles::<u8, 32>(&mut r, 255);
            angles::<u16, 16>(&mut r, 1023);
            angles::<u16, 32>(&mut r, 1023);
        }
    }
}

fn predictions<S: Sample + std::fmt::Debug>(r: &mut Random, [w, h]: [usize; 2], depth: u32) {
    let (at, stride) = (r.below(4) as usize, w + r.below(9) as usize);
    let what = format!("{w}x{h}, {depth} bits");
    let room = vec![S::new(9); at + stride * (h - 1) + w];
    // Any 16 bits, as a prediction can wrap.
    let [p, q] = [0; 2].map(|_| {
        let v = numbers(r, w * h, -32768, 32767);
        v.iter().map(|&v| v as i16).collect::<Vec<_>>()
    });
    fn to<S>(data: &mut [S], at: usize, stride: usize) -> Target<'_, S> {
        Target { data, at, stride }
    }
    // log2WD is 14 less the bit depth and up to 7 more, a weight 1 << 7 and 127 more at most.
    let up = depth - 8;
    let e = Explicit {
        log2: 14 - depth + r.below(8) as u32,
        lists: [0; 2].map(|_| {
            let [weight, offset] = [(-128, 255), (-128, 127)].map(|(a, b)| numbers(r, 1, a, b)[0]);
            (weight, offset << up)
        }),
    };
    same(
        &room,
        &what,
        |o| put_weighted(to(o, at, stride), &p, w, depth, e.log2, e.lists[0]),
        |o| put::weighted(to(o, at, stride), &p, w, depth, e.log2, e.lists[0]),
    );
    same(
        &room,
        &what,
        |o| put_weighted_mean(to(o, at, stride), &p, &q, w, depth, e),
        |o| put::weighted_mean(to(o, at, stride), &p, &q, w, depth, e),
    );
    same(
        &room,
        &what,
        |o| put_one(to(o, at, stride), &p, w, depth),
        |o| put::one(to(o, at, stride), &p, w, depth),
    );
    same(
        &room,
        &what,
        |o| put_mean(to(o, at, stride), &p, &q, w, depth),
        |o| put::mean(to(o, at, stride), &p, &q, w, depth),
    );
}

#[test]
fn weighted_predictions_match_their_twins() {
    let mut r = Random(0x5EED_0006);
    for _ in 0..TIMES * 4 {
        for w in SIZES {
            let h = if cfg!(miri) {
                3
            } else {
                1 + r.below(64) as usize
            };
            predictions::<u8>(&mut r, [w, h], 8);
            predictions::<u16>(&mut r, [w, h], 10);
        }
    }
}

fn copies<S: Sample + std::fmt::Debug>(r: &mut Random, most: i32) {
    let (w, lines) = (1 + r.below(40) as usize, 1 + r.below(5) as usize);
    let stride = w + r.below(20) as usize;
    let area = Area {
        at: r.below(17) as usize,
        to: r.below(17) as usize,
        stride,
        w,
        lines,
    };
    let n = stride * lines + 17;
    let src: Vec<S> = numbers(r, n, 0, most).into_iter().map(S::new).collect();
    let mut out = vec![S::new(1); n];
    let mut expected = out.clone();
    for line in 0..lines {
        for x in 0..w {
            expected[area.to + line * stride + x] = src[area.at + line * stride + x];
        }
    }
    copy_lines(&src, &mut out, area);
    assert_eq!(out, expected, "{area:?}");
}

#[test]
fn copied_lines_are_the_ones_asked_for() {
    let mut r = Random(0x5EED_000A);
    for _ in 0..TIMES * 40 {
        copies::<u8>(&mut r, 255);
        copies::<u16>(&mut r, 1023);
    }
}

fn outputs<S: Sample + std::fmt::Debug>(r: &mut Random, most: i32, up: u32) {
    let n = r.below(100) as usize;
    let mut some =
        |n: usize| -> Vec<S> { numbers(r, n, 0, most).into_iter().map(S::new).collect() };
    let (u, v) = (some(n), some(n));
    // From any place, a register's or not, with room after that stays as it is.
    let skip = r.below(17) as usize;
    let mut to = vec![S::new(1); n + skip + 3];
    copy(&u, &mut to[skip..skip + n]);
    assert_eq!(to[skip..skip + n], u);
    assert!(
        to[..skip]
            .iter()
            .chain(&to[skip + n..])
            .all(|&s| s == S::new(1))
    );
    let room = vec![7u8; 2 * n * size_of::<S>() + skip];
    same(
        &room,
        "pairs",
        |o| pairs(&u, &v, up, &mut o[skip..]),
        |o| output::pairs(&u, &v, up, &mut o[skip..]),
    );
    let words: Vec<u16> = u.iter().map(|s| s.int() as u16).collect();
    same(
        &vec![7u8; 2 * n + skip],
        "raised",
        |o| raised(&words, 6, &mut o[skip..]),
        |o| output::raised(&words, 6, &mut o[skip..]),
    );
}

#[test]
fn finished_samples_are_written_as_their_twins_write_them() {
    let mut r = Random(0x5EED_0007);
    for _ in 0..times(40) {
        outputs::<u8>(&mut r, 255, 0);
        outputs::<u16>(&mut r, 1023, 6);
    }
}

fn offsets<S: Sample + std::fmt::Debug>(r: &mut Random, depth: u32) {
    let most = (1i32 << depth) - 1;
    let n = 1 + r.below(70) as usize;
    let lines: [Vec<S>; 3] = [0; 3].map(|_| picture(r, n, 1, most));
    let [s, n0, n1] = &lines;
    let largest = if depth == 8 { 7 } else { 31 };
    let by = numbers(r, 4, -largest, largest);
    let by = [by[0], by[1], by[2], by[3]].map(|v| v as i16);
    let what = format!("{n} samples, {by:?}");
    let room = vec![S::new(3); n];
    same(
        &room,
        &what,
        |o| edge_line([s, n0, n1], o, by, most as i16),
        |o| sao::edge_line([s, n0, n1], o, by, most as i16),
    );
    let position = r.below(32) as u8;
    let any: Vec<S> = numbers(r, n, 0, most).into_iter().map(S::new).collect();
    for s in [s, &any] {
        same(
            &room,
            &what,
            |o| band_line(s, o, position, by, depth),
            |o| sao::band_line(s, o, position, by, depth),
        );
    }
}

#[test]
fn sample_offsets_match_their_twins() {
    let mut r = Random(0x5EED_0008);
    for _ in 0..times(100) {
        offsets::<u8>(&mut r, 8);
        offsets::<u16>(&mut r, 10);
    }
}

#[test]
fn offsets_of_whole_lines_match_their_twins() {
    use crate::twins::{Step, step};
    let mut r = Random(0x5EED_000B);
    for _ in 0..times(100) {
        // Lines that fill cache lines whole, which go past the caches, and others.
        let stride = if r.one_in(2) {
            64
        } else {
            1 + r.below(70) as usize
        };
        for bytes in [true, false] {
            let most = if bytes { 255 } else { 1023 };
            let from: Vec<u16> = picture(&mut r, stride, 5, most);
            let by = numbers(&mut r, 4, -7, 7);
            let offsets = Step::LineOffsets {
                from: &from,
                stride,
                class: r.below(4) as usize,
                band: r.one_in(2).then(|| r.below(32) as u8),
                offsets: [by[0], by[1], by[2], by[3]].map(|v| v as i16),
                aligned: r.one_in(2),
            };
            let room = vec![0; from.len()];
            let [vector, twin] = [true, false].map(|v| step(v, bytes, offsets, &room));
            assert_eq!(vector, twin, "{offsets:?}");
        }
    }
}
