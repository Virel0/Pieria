use std::ops::Range;

use super::*;
use crate::weights::{CHROMA, LUMA};

mod lying;
mod standing;

/// The luma of a moment `t` fields in, at each place.
type Scene<'a> = dyn Fn(usize, usize, usize) -> u8 + 'a;

/// A picture `w` by `h` of the scene, its top line's field of moment `top` and the other of `bottom`;
/// its chroma is the scene at every other place, and the same upside down in value.
fn woven([w, h]: [usize; 2], [top, bottom]: [usize; 2], scene: &Scene<'_>) -> Vec<u8> {
    let at = |y: usize| if y.is_multiple_of(2) { top } else { bottom };
    let mut out = Vec::new();
    for y in 0..h {
        out.extend((0..w).map(|x| scene(at(y), x, y)));
    }
    for y in 0..h.div_ceil(2) {
        for x in 0..w.div_ceil(2) {
            let s = scene(at(y), 2 * x, 2 * y);
            out.extend([s, 255 - s]);
        }
    }
    out
}

/// The same with 10 bits, the scene's in the high ones and `low` in the rest.
fn deep(picture: &[u8], low: u16) -> Vec<u8> {
    let samples = picture.iter().map(|&s| (u16::from(s) << 2 | low) << 6);
    samples.flat_map(u16::to_le_bytes).collect()
}

fn shape([w, h]: [usize; 2], depth: u8) -> Shape {
    Shape {
        size: [w, h].map(|side| side as u32),
        depth,
    }
}

/// The picture made, or none where it's whole.
fn made(
    (size, depth): ([usize; 2], u8),
    now: (&[u8], First),
    near: Near<&[u8]>,
) -> Option<Vec<u8>> {
    let mut first: Option<Option<Vec<u8>>> = None;
    for at in simd::sets() {
        let mut out = vec![1, 2, 3];
        let mut deinterlacer = Deinterlacer::at(at, Threads::ONE, &Limits::default());
        let changed = deinterlacer.picture(shape(size, depth), now, near, &mut out);
        let got = match changed.unwrap() {
            true => Some(out),
            false => {
                assert_eq!(out, [1, 2, 3], "a whole picture leaves the room alone");
                None
            }
        };
        assert!(*first.get_or_insert_with(|| got.clone()) == got, "{at:?}");
    }
    first.unwrap()
}

/// Smooth detail in both directions, `t` fields after it set off to the right at `speed` samples a
/// field.
fn waves(speed: usize) -> Box<Scene<'static>> {
    Box::new(move |t, x, y| {
        let x = (x + 1000 - speed * t) as f64;
        let v = (x / 5.0).sin() * 50.0 + (x / 11.0 + y as f64 / 7.0).cos() * 50.0;
        (128.0 + v) as u8
    })
}

/// The mean square error of `a`.
fn error(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let squares = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| f64::from(a.abs_diff(b)).powi(2));
    squares.sum::<f64>() / a.len() as f64
}

/// Small under Miri, which takes minutes for what the processor does in moments.
const SIZE: [usize; 2] = if cfg!(miri) { [37, 20] } else { [97, 50] };

/// Every sample by itself, so that only its own field's lines tell anything of it.
fn noise(_: usize, x: usize, y: usize) -> u8 {
    let n = (x as u32 * 7919 + y as u32 * 104_729).wrapping_mul(2_654_435_761);
    (n >> 24) as u8
}

#[test]
fn a_still_picture_keeps_every_line() {
    let still = woven(SIZE, [0, 1], &noise);
    for first in [First::Top, First::Bottom] {
        for near in [Near::Before(&still[..]), Near::After(&still)] {
            assert_eq!(made((SIZE, 8), (&still, first), near), Some(still.clone()));
        }
        let (still, near) = (deep(&still, 3), deep(&still, 3));
        let got = made((SIZE, 10), (&still, first), Near::Before(&near));
        assert_eq!(got, Some(still));
    }
}

#[test]
fn a_moving_picture_is_made_of_the_moment_of_its_first_field() {
    let scene = waves(3);
    let top = |t: usize| woven(SIZE, [t, t + 1], &scene);
    let bottom = |t: usize| woven(SIZE, [t + 1, t], &scene);
    let truth = woven(SIZE, [4, 4], &scene);
    for (first, of) in [
        (First::Top, &top as &dyn Fn(usize) -> Vec<u8>),
        (First::Bottom, &bottom),
    ] {
        let now = of(4);
        for (near, name) in [
            (Near::Before(&of(2)[..]), "before"),
            (Near::After(&of(6)), "after"),
            (Near::Alone, "alone"),
        ] {
            let got = made((SIZE, 8), (&now, first), near).unwrap();
            let (left, was) = (error(&got, &truth), error(&now, &truth));
            assert!(left * 20.0 < was, "{first:?}, {name}: {left} of {was}");
            // The first field's lines are its own, luma's and chroma's.
            let (w, h) = (SIZE[0], SIZE[1]);
            let own = usize::from(first == First::Bottom);
            for y in (own..h).step_by(2) {
                assert_eq!(got[y * w..][..w], now[y * w..][..w]);
            }
            let (got, now) = (&got[w * h..], &now[w * h..]);
            for y in (own..h / 2).step_by(2) {
                assert_eq!(got[y * (w + 1)..][..w + 1], now[y * (w + 1)..][..w + 1]);
            }
        }
    }
}

#[test]
fn ten_bits_come_out_as_eight_do() {
    let scene = waves(2);
    let [before, now] = [2, 4].map(|t| woven(SIZE, [t, t + 1], &scene));
    let eight = made((SIZE, 8), (&now, First::Top), Near::Before(&before)).unwrap();
    let ten = made(
        (SIZE, 10),
        (&deep(&now, 0), First::Top),
        Near::Before(&deep(&before, 0)),
    );
    let ten = ten.unwrap();
    let mut apart = 0;
    for (&eight, ten) in eight.iter().zip(ten.as_chunks::<2>().0) {
        let ten = u16::from_le_bytes(*ten);
        assert_eq!(ten & 63, 0);
        apart += u32::from((ten >> 6).abs_diff(u16::from(eight) << 2));
    }
    // Two steps of ten bits at most, rounding in eight bits being half a step of those, and now and
    // then another edge where that settles which is best.
    assert!(apart < 2 * eight.len() as u32, "{apart}");
}

#[test]
fn film_keeps_its_frames_and_a_telecine_gets_them_back() {
    let size = [160, 96];
    let scene = waves(6);
    let whole = |t: usize| woven(size, [t, t], &scene);
    for first in [First::Top, First::Bottom] {
        let (now, before) = (whole(3), whole(2));
        // Both of a frame's fields are of its own moment.
        for near in [Near::Before(&before[..]), Near::After(&before)] {
            assert_eq!(made((size, 8), (&now, first), near), None);
        }
        // A frame whose field shown last is the next film frame's, after one of this one alone.
        let mixed = match first {
            First::Top => woven(size, [2, 3], &scene),
            First::Bottom => woven(size, [3, 2], &scene),
        };
        let got = made((size, 8), (&mixed, first), Near::Before(&before));
        assert_eq!(got, Some(before.clone()));
        // With ten bits the same.
        let (mixed, before) = (deep(&mixed, 1), deep(&before, 1));
        let got = made((size, 10), (&mixed, first), Near::Before(&before));
        assert_eq!(got, Some(before));
    }
}

#[test]
fn nothing_of_the_scene_before_a_cut_shows() {
    let scene = waves(1);
    let before = woven(SIZE, [0, 0], &|_, x, y| 255 - scene(0, 3 * x, y));
    let now = woven(SIZE, [4, 5], &scene);
    let got = made((SIZE, 8), (&now, First::Top), Near::Before(&before)).unwrap();
    let truth = woven(SIZE, [4, 4], &scene);
    let left = error(&got, &truth);
    assert!(left < 30.0, "{left}");
}

#[test]
fn every_size_has_its_lines() {
    let widths = match cfg!(miri) {
        true => vec![1, 15, 18, 33],
        false => (1..=40).chain([63, 64, 65, 100]).collect(),
    };
    for w in widths {
        for h in [1, 2, 3, 4, 5, 7, 16, 17, 33] {
            let size = [w, h];
            let [before, now] =
                [0, 1].map(|t| woven(size, [t, t], &|t, x, y| noise(0, x + 50 * t, y)));
            for first in [First::Top, First::Bottom] {
                for near in [Near::Before(&before[..]), Near::After(&before), Near::Alone] {
                    let got = made((size, 8), (&now, first), near);
                    assert!(got.is_none() || h > 1, "{size:?}");
                    let deep_near = near.map(|near| deep(near, 2));
                    let near = match &deep_near {
                        Near::Before(near) => Near::Before(&near[..]),
                        Near::After(near) => Near::After(&near[..]),
                        Near::Alone => Near::Alone,
                    };
                    let got = made((size, 10), (&deep(&now, 1), first), near);
                    assert!(got.is_none() || h > 1, "{size:?}");
                }
            }
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "pictures large enough to share take it hours")]
fn every_count_of_threads_makes_the_same_picture() {
    let scene = waves(2);
    for size in [[1281, 821], [1600, 1311]] {
        let whole = |t: usize| woven(size, [t, t], &scene);
        let [before, now] = [2, 4].map(|t| woven(size, [t, t + 1], &scene));
        // Filtered, and a telecine's, which takes the lines of the picture before.
        for (now, before) in [(now, before), (woven(size, [2, 3], &scene), whole(2))] {
            let mut first = None;
            for threads in [1, 2, 3, 4] {
                let limits = Limits::default();
                let mut deinterlacer = Deinterlacer::threaded(Threads::new(threads), &limits);
                let (given, mut out) = ((&now[..], First::Top), Vec::new());
                let near = Near::Before(&before[..]);
                let made = deinterlacer.picture(shape(size, 8), given, near, &mut out);
                assert!(made.unwrap());
                assert!(
                    *first.get_or_insert_with(|| out.clone()) == out,
                    "{threads}"
                );
            }
        }
    }
}

#[test]
fn what_is_no_picture_is_refused() {
    let mut deinterlacer = Deinterlacer::new(&Limits::default());
    let now = woven(SIZE, [0, 1], &noise);
    let mut ask = |shape, now: &[u8], near: Near<&[u8]>| {
        let mut out = Vec::new();
        deinterlacer
            .picture(shape, (now, First::Top), near, &mut out)
            .unwrap_err()
    };
    let size = "a picture to deinterlace isn't of the size it's said to be";
    let short = &now[1..];
    for error in [
        ask(shape(SIZE, 8), short, Near::Alone),
        ask(shape(SIZE, 10), &now, Near::Alone),
        ask(shape(SIZE, 8), &now, Near::Before(short)),
    ] {
        assert_eq!(error, Error::Invalid { at: 0, what: size });
    }
    let deep = deep(&now, 0);
    let error = ask(shape(SIZE, 12), &deep, Near::Alone);
    assert!(matches!(error, Error::Unsupported { .. }));
    let error = ask(shape([1 << 20, 1 << 20], 8), &now, Near::Alone);
    assert!(matches!(error, Error::TooLarge { .. }));
}

#[test]
fn the_weights_of_every_class_add_up() {
    for weights in [LUMA, CHROMA] {
        for class in 0..weights::CLASSES {
            let of = |weights: [i8; weights::CLASSES]| i32::from(weights[class]);
            let twice = of(weights.kept) + of(weights.woven);
            let once = of(weights.edge) + of(weights.median) + of(weights.far);
            assert_eq!(2 * twice + once - of(weights.around), 64, "{class}");
            // In 16 bits, and the far lines' weight moved up by 32 in eight.
            let above = 2 * twice + of(weights.edge) + of(weights.median) + of(weights.far).max(0);
            assert!(above <= 128 && of(weights.far) >= -32, "{class}");
        }
    }
    assert_eq!(
        [0, 7, 8, 11, 12, 35, 36, 255].map(weights::class),
        [0, 7, 8, 8, 9, 14, 15, 15]
    );
}

/// Hard-edged letters in strokes of two lines, one line further up with each field, as credits roll.
fn rolling(t: usize, x: usize, y: usize) -> u8 {
    let y = y + t;
    let letter = (x / 12 * 7 + y / 20 * 5) % 4;
    let (x, y) = (x % 12 / 2, y % 20 / 2);
    let ink = x < 5
        && y < 7
        && match letter {
            0 => x == 0 || y % 3 == 0,
            1 => x == 2 || y == 0,
            2 => x == 0 || x == 4 || y == 3,
            _ => false,
        };
    if ink { 235 } else { 16 }
}

/// The two moments of the lines of a picture `t` fields in, of which `first` is the earlier.
fn fields(first: First, t: usize) -> [usize; 2] {
    match first {
        First::Top => [t, t + 1],
        First::Bottom => [t + 1, t],
    }
}

#[test]
#[cfg_attr(miri, ignore = "so many pictures take it hours")]
fn text_rolling_by_a_line_a_field_is_no_film() {
    let size = [160, 96];
    for first in [First::Top, First::Bottom] {
        let missing = usize::from(first == First::Top);
        for t in 2..24 {
            let of = |t| woven(size, fields(first, t), &rolling);
            let (before, now, after) = (of(t - 2), of(t), of(t + 2));
            // Each line of either picture's other field is like one beside it, and so combs nowhere.
            let got = made((size, 8), (&now, first), Near::After(&after));
            assert!(got.is_some(), "{first:?} {t}: whole");
            let got = made((size, 8), (&now, first), Near::Before(&before)).unwrap();
            let same = |y: usize| got[y * size[0]..][..size[0]] == before[y * size[0]..][..size[0]];
            let taken = (missing..size[1]).step_by(2).all(same);
            assert!(!taken, "{first:?} {t}: of the picture before");
        }
    }
}

#[test]
fn a_line_at_the_edge_doesnt_settle_what_a_picture_is() {
    let size = [160, 96];
    for first in [First::Top, First::Bottom] {
        // The picture gets lighter all over, and a bar comes in over the edge in its second field.
        let edge = if first == First::Top { size[1] - 1 } else { 0 };
        let scene = |t: usize, x: usize, y: usize| match t >= 3 && y == edge {
            true => 235,
            false => (20 + x / 4 + y / 2 + 2 * t) as u8,
        };
        let [before, now] = [0, 2].map(|t| woven(size, fields(first, t), &scene));
        let got = made((size, 8), (&now, first), Near::Before(&before)).unwrap();
        // A missing line far from there is of its moment, two steps from the picture before's.
        let y = size[1] / 2 + edge % 2;
        let line = got[y * size[0]..][..size[0]].iter().zip(0..);
        let most = line.map(|(&s, x)| s.abs_diff(scene(2, x, y))).max();
        assert!(most <= Some(1), "{first:?}: {most:?}");
    }
}

#[test]
fn a_ticker_in_the_last_lines_of_a_film_is_seen() {
    // No whole number of tiles high, as 1080 lines aren't.
    let size = [160, 104];
    let film = waves(6);
    let scene = |t: usize, x: usize, y: usize| match y >= 96 {
        true => 16 + 200 * u8::from((x + 3 * t) % 20 < 10),
        false => film(t / 2, x, y),
    };
    for first in [First::Top, First::Bottom] {
        let [before, now] = [2, 4].map(|t| woven(size, fields(first, t), &scene));
        for near in [Near::Before(&before[..]), Near::After(&before)] {
            assert!(made((size, 8), (&now, first), near).is_some(), "{first:?}");
        }
    }
}

#[test]
fn a_picture_that_only_repeats_another_is_told_from_one_that_moves_little() {
    let scene = waves(3);
    let of = |t: usize| woven(SIZE, [t, t + 1], &scene);
    let coded: Vec<u8> = of(4)
        .iter()
        .zip(0..)
        .map(|(&s, n)| s ^ (n % 5 == 0) as u8)
        .collect();
    let little = woven(SIZE, [4, 5], &|t, x, y| scene(t, x, y).saturating_add(3));
    let less = woven(SIZE, [4, 5], &|t, x, y| scene(t, x, y).saturating_add(6));
    for at in simd::sets() {
        let deinterlacer = Deinterlacer::at(at, Threads::ONE, &Limits::default());
        let alike = |depth, [a, b]: [&Vec<u8>; 2], other: Option<&Vec<u8>>| {
            let other = other.map(Vec::as_slice);
            deinterlacer
                .alike(shape(SIZE, depth), [a, b], other)
                .unwrap()
        };
        let (now, before) = (of(4), of(2));
        for repeat in [&now, &coded] {
            assert!(alike(8, [repeat, &now], None));
            assert!(alike(8, [repeat, &now], Some(&before)));
            let [repeat, now, before] = [repeat, &now, &before].map(|p| deep(p, 1));
            assert!(alike(10, [&repeat, &now], Some(&before)));
        }
        assert!(!alike(8, [&now, &before], None));
        // What moves as little as it did before repeats nothing, nor does what stands still.
        assert!(alike(8, [&little, &now], None));
        assert!(!alike(8, [&less, &little], Some(&now)));
        assert!(!alike(8, [&now, &now], Some(&now)));
        let short = deinterlacer.alike(shape(SIZE, 8), [&now, &now[1..]], None);
        assert!(short.is_err());
    }
}
