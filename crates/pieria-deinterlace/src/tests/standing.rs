//! What is told from several pictures: detail that stands still while the picture moves around it.

use super::*;

/// The pictures made of `pictures` in turn at `at` by `threads`, each from the one before it and the
/// first from the second; one that is whole as it is given.
fn run(
    (at, threads): (Level, usize),
    (size, depth, first): ([usize; 2], u8, First),
    pictures: &[Vec<u8>],
) -> Vec<Vec<u8>> {
    let threads = Threads::new(threads);
    let mut deinterlacer = Deinterlacer::at(at, threads, &Limits::default());
    let made = pictures.iter().enumerate().map(|(n, now)| {
        let near = match n {
            0 => Near::After(&pictures[1][..]),
            n => Near::Before(&pictures[n - 1][..]),
        };
        let mut out = Vec::new();
        let given = (&now[..], first);
        let changed = deinterlacer.picture(shape(size, depth), given, near, &mut out);
        if changed.unwrap() { out } else { now.clone() }
    });
    made.collect()
}

/// Waves that run by, with strokes of a line each over them that stand still.
fn with_logo(t: usize, x: usize, y: usize) -> u8 {
    match y % 7 == 3 && (10..30).contains(&x) {
        true => 235,
        false => (80.0 + ((x + 3 * t) as f64 / 4.0).sin() * 40.0) as u8,
    }
}

/// Pictures `range` of a scene whose fields are shown `first` first.
fn of(scene: &Scene<'_>, (size, first): ([usize; 2], First), count: usize) -> Vec<Vec<u8>> {
    let pictures = (0..count).map(|n| woven(size, fields(first, 2 * n), scene));
    pictures.collect()
}

#[test]
fn a_logo_keeps_its_lines_whatever_moves_around_it() {
    let size @ [w, high] = [48, 32];
    let count = 6;
    for first in [First::Top, First::Bottom] {
        let pictures = of(&with_logo, (size, first), count);
        let got = run((simd::level(), 1), (size, 8, first), &pictures);
        // How far off the missing lines are, the strokes and the lines beside them.
        let off = |n: usize, strokes: bool| {
            let truth = woven(size, [2 * n; 2], &with_logo);
            let missing = usize::from(first == First::Top);
            let lines = (4..high - 4).filter(|y| y % 2 == missing);
            let lines = lines.filter(|y| match strokes {
                true => y % 7 == 3,
                false => [2, 4].contains(&(y % 7)),
            });
            let of = |line: usize| line * w + 12..line * w + 28;
            let each = lines.map(|y| error(&got[n][of(y)], &truth[of(y)]));
            each.reduce(f64::max).unwrap()
        };
        assert!(off(0, true) > 1000.0, "{first:?}");
        for n in 3..count {
            assert!(off(n, true) < 0.1, "{first:?} {n}: {}", off(n, true));
        }
        // What moves beside a stroke isn't made of it, nor before its own line has been told.
        for n in 2..count {
            assert!(off(n, false) < 1500.0, "{first:?} {n}: {}", off(n, false));
        }
        // With ten bits the same.
        let deep: Vec<_> = pictures.iter().map(|p| deep(p, 0)).collect();
        let got = run((simd::level(), 1), (size, 10, first), &deep);
        let y = if first == First::Top { 17 } else { 10 };
        let of = 2 * (y * w + 12)..2 * (y * w + 28);
        assert_eq!(got[5][of.clone()], deep[5][of]);
    }
}

#[test]
fn detail_that_runs_by_is_not_taken_for_a_logo() {
    // Lines so close that many a sample meets its like in the next picture.
    let scene = |t: usize, x: usize, y: usize| {
        let (x, y) = (x as f64, (y + 4 * t) as f64);
        let (slow, fast) = (
            (x / 17.0 + y * 0.7).cos(),
            (x / 9.0).sin() * (y * 1.3).cos(),
        );
        (128.0 + 50.0 * fast + 40.0 * slow) as u8
    };
    let size = if cfg!(miri) { [48, 32] } else { [160, 96] };
    for first in [First::Top, First::Bottom] {
        let pictures = of(&scene, (size, first), if cfg!(miri) { 4 } else { 12 });
        let got = run((simd::level(), 1), (size, 8, first), &pictures);
        let (mut left, mut was) = (0.0, 0.0);
        for (n, (got, now)) in got.iter().zip(&pictures).enumerate() {
            let truth = woven(size, [2 * n; 2], &scene);
            left += error(got, &truth);
            was += error(now, &truth);
        }
        assert!(left < 0.4 * was, "{first:?}: {left} of {was}");
    }
}

#[test]
fn what_moves_slowly_is_made_of_nothing_lighter_or_darker_than_around_it() {
    // Hard edges that move by a sample a field; the lines further away would overshoot them.
    let scene = |t: usize, x: usize, y: usize| 60 + 12 * u8::from((x + y + t) % 16 < 8);
    for first in [First::Top, First::Bottom] {
        let pictures = of(&scene, (SIZE, first), 3);
        for got in run((simd::level(), 1), (SIZE, 8, first), &pictures) {
            let luma = &got[..SIZE[0] * SIZE[1]];
            assert!(luma.iter().all(|s| (60..=72).contains(s)), "{first:?}");
        }
    }
}

#[test]
fn every_level_counts_the_same() {
    let widths = match cfg!(miri) {
        true => vec![1, 17, 33],
        false => (1..=40).chain([63, 64, 65, 100]).collect(),
    };
    for w in widths {
        for h in [2, 3, 5, 12, 17] {
            // Noise that moves by little where a sample says so, and by much elsewhere.
            let some = |t: usize, x: usize, y: usize| match noise(1, x / 3, y) {
                still @ 0..150 => noise(0, x, y) / 2 + (noise(0, x + 41 * t, y) % (still / 8 + 1)),
                _ => noise(0, x + 50 * t, y),
            };
            // Samples that stand still or go from one end of the range to the other.
            let ends = |t: usize, x: usize, y: usize| match noise(1, x / 5, y) {
                0..180 => 255 * (noise(0, x, y) >> 7),
                _ => noise(0, x + 50 * t, y),
            };
            let scenes = [&some as &Scene<'_>, &ends].into_iter();
            for (scene, first) in scenes.flat_map(|s| [(s, First::Top), (s, First::Bottom)]) {
                let pictures = of(scene, ([w, h], first), if cfg!(miri) { 3 } else { 7 });
                let each = simd::sets().into_iter();
                let mut each = each.map(|at| run((at, 1), ([w, h], 8, first), &pictures));
                let twins = each.next().unwrap();
                assert!(each.all(|got| got == twins), "{w}x{h}");
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "pictures large enough to share take it hours")]
fn every_count_of_threads_counts_the_same() {
    for size in [[1281, 821], [1600, 1311]] {
        for first in [First::Top, First::Bottom] {
            let pictures = of(&with_logo_everywhere, (size, first), 5);
            let run = |threads| run((simd::level(), threads), (size, 8, first), &pictures);
            let one = run(1);
            assert!([2, 3, 4].into_iter().all(|threads| run(threads) == one));
        }
    }
}

/// The same with a stroke in every third line, so that one is at every share's edge.
fn with_logo_everywhere(t: usize, x: usize, y: usize) -> u8 {
    match y % 3 == 1 && x % 20 < 15 {
        true => 235,
        false => (60 + (x + 2 * t) % 40 + y % 50) as u8,
    }
}
