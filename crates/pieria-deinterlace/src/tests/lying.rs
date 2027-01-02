//! Pictures read where they lie, and made a part or a line at a time.

use super::*;

/// The samples of `picture`, NV12's of `size`, in two buffers a field, or one where `together`, with
/// `gap` samples after each line.
struct Apart {
    size: [u32; 2],
    planes: [([Vec<u8>; 2], usize); 3],
}

impl Apart {
    fn new(size @ [w, h]: [usize; 2], picture: &[u8], gap: usize) -> Self {
        let (luma, chroma) = picture.split_at(w * h);
        let of = |channel: usize| chroma.iter().skip(channel).step_by(2).copied().collect();
        let planes: [(Vec<u8>, usize); 3] = [
            (luma.to_vec(), w),
            (of(0), w.div_ceil(2)),
            (of(1), w.div_ceil(2)),
        ];
        let planes = planes.map(|(samples, wide)| {
            let field = |first: usize| {
                let lines = samples.chunks(wide).skip(first).step_by(2);
                let gap = vec![9; gap];
                lines.flat_map(|line| [line, &gap].concat()).collect()
            };
            ([field(0), field(1)], wide + gap)
        });
        Self {
            size: size.map(|side| side as u32),
            planes,
        }
    }

    fn lying(&self) -> Lying<'_> {
        Lying {
            size: self.size,
            planes: self.planes.each_ref().map(|(fields, stride)| Fields {
                samples: fields.each_ref().map(Vec::as_slice),
                stride: *stride,
            }),
        }
    }
}

/// NV12's `picture` with all of Cb and then all of Cr.
fn planar([w, h]: [usize; 2], picture: &[u8]) -> Vec<u8> {
    let (luma, chroma) = picture.split_at(w * h);
    let of = |channel| chroma.iter().skip(channel).step_by(2);
    luma.iter().chain(of(0)).chain(of(1)).copied().collect()
}

/// Waves that run by behind strokes that stand still, or noise of which some stands still.
fn scenes() -> [Box<Scene<'static>>; 2] {
    let strokes = |t: usize, x: usize, y: usize| match y % 3 == 1 && x % 20 < 15 {
        true => 235,
        false => (60 + (x + 2 * t) % 40 + y % 50) as u8,
    };
    let some = |t: usize, x: usize, y: usize| match noise(1, x / 3, y) {
        still @ 0..150 => noise(0, x, y) / 2 + (noise(0, x + 41 * t, y) % (still / 8 + 1)),
        _ => noise(0, x + 50 * t, y),
    };
    [Box::new(strokes), Box::new(some)]
}

/// The lines of a picture in parts that overlap as `reaches` say, each line as the last one has it.
fn in_parts(making: Making<'_, '_>, [w, h]: [usize; 2], reaches: &[Range<usize>]) -> Vec<u8> {
    let (wide, high) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0; w * h + 2 * wide * high];
    for (mut maker, reach) in making.parts(reaches).into_iter().zip(reaches) {
        let half = reach.start / 2..reach.end.div_ceil(2);
        let planes = [
            (0, w, reach.clone()),
            (w * h, wide, half.clone()),
            (w * h + wide * high, wide, half),
        ];
        // Two planes' lines may be asked for in turns.
        let most = reach.len();
        for n in 0..most {
            for (plane, (start, wide, lines)) in planes.iter().enumerate() {
                let Some(y) = lines.clone().nth(n) else {
                    continue;
                };
                let out = &mut out[start + y * wide..][..*wide];
                match maker.lent(plane, y) {
                    Some(line) => out.copy_from_slice(line),
                    None => maker.make(plane, y, out),
                }
            }
        }
    }
    out
}

#[test]
fn a_picture_read_where_it_lies_is_made_as_its_copy_is() {
    let sizes: &[[usize; 2]] = match cfg!(miri) {
        true => &[[37, 12]],
        false => &[[97, 50], [160, 97], [33, 7], [7, 9], [16, 2], [1, 1]],
    };
    for &size in sizes {
        for scene in scenes() {
            for first in [First::Top, First::Bottom] {
                let count = if cfg!(miri) { 3 } else { 9 };
                let pictures: Vec<_> = (0..count)
                    .map(|n| woven(size, fields(first, 2 * n), &scene))
                    .collect();
                let apart: Vec<_> = pictures.iter().map(|p| Apart::new(size, p, 3)).collect();
                each_way((size, first), &pictures, &apart);
            }
        }
    }
}

/// Checks that `pictures` come out of `apart`, the same where they lie, as they do of copies.
fn each_way((size, first): ([usize; 2], First), pictures: &[Vec<u8>], apart: &[Apart]) {
    let limits = Limits::default();
    let mut copies = Deinterlacer::new(&limits);
    let mut lying = Deinterlacer::new(&limits);
    for n in 0..pictures.len() {
        let (near, near_lying) = match n.checked_sub(1) {
            Some(before) => (
                Near::Before(&pictures[before][..]),
                Near::Before(apart[before].lying()),
            ),
            None => (Near::After(&pictures[1][..]), Near::After(apart[1].lying())),
        };
        let near_lying = match &near_lying {
            Near::Before(near) => Near::Before(near),
            Near::After(near) => Near::After(near),
            Near::Alone => Near::Alone,
        };
        // Now and then a picture that only repeats the last one.
        let repeats = n % 4 == 3;
        let (now, mut want) = ((&pictures[n][..], first), Vec::new());
        let changed = match near {
            Near::Before(near) if repeats => copies.again(shape(size, 8), now, near, &mut want),
            near => copies.picture(shape(size, 8), now, near, &mut want),
        };
        let now = apart[n].lying();
        let making = lying.lying((&now, first), near_lying, repeats).unwrap();
        assert_eq!(making.is_some(), changed.unwrap());
        let Some(making) = making else {
            continue;
        };
        // One way after another, what stands still being told by all those before.
        let h = size[1];
        let mut out = vec![1, 2, 3];
        match n % 4 {
            0 => {
                making.whole(false, &mut out).unwrap();
                assert!(out == want, "{size:?} {first:?} {n}");
                continue;
            }
            1 => making.whole(true, &mut out).unwrap(),
            2 => out = in_parts(making, size, &[0..h * 2 / 3, h / 3..h, 0..0]),
            _ => out = in_parts(making, size, std::slice::from_ref(&(0..h))),
        }
        assert!(out == planar(size, &want), "{size:?} {first:?} {n}");
    }
    // And they are told from repeats the same way.
    for (a, b) in [(0, 1), (1, 1)] {
        let near = [&pictures[a][..], &pictures[b][..]];
        let want = copies.alike(shape(size, 8), near, Some(&pictures[2]));
        let near = [&apart[a].lying(), &apart[b].lying()];
        let got = copies.alike_lying(near, Some(&apart[2].lying()));
        assert_eq!(got, want);
    }
}

#[test]
fn what_stands_still_is_told_the_same_whatever_the_parts() {
    let size @ [_, h] = [48, 11];
    // Each picture's parts after the last one's: of a single line, fewer than before, and more again.
    let parts = |n: usize| match n % 7 {
        0 => vec![0..1, 0..h],
        1 | 4 => std::iter::once(0..h).collect(),
        2 => (0..h).map(|y| y..y + 1).collect(),
        3 | 5 => vec![0..h, h / 2..h],
        _ => vec![0..4, 3..4, 4..h],
    };
    for scene in scenes() {
        for first in [First::Top, First::Bottom] {
            let count = if cfg!(miri) { 4 } else { 21 };
            let pictures: Vec<_> = (0..count)
                .map(|n| woven(size, fields(first, 2 * n), &scene))
                .collect();
            let apart: Vec<_> = pictures.iter().map(|p| Apart::new(size, p, 0)).collect();
            let limits = Limits::default();
            let mut copies = Deinterlacer::new(&limits);
            let mut lying = Deinterlacer::new(&limits);
            for n in 1..count {
                let (now, near) = (
                    (&pictures[n][..], first),
                    Near::Before(&pictures[n - 1][..]),
                );
                let mut want = Vec::new();
                copies
                    .picture(shape(size, 8), now, near, &mut want)
                    .unwrap();
                let (now, before) = (apart[n].lying(), apart[n - 1].lying());
                let making = lying.lying((&now, first), Near::Before(&before), false);
                let Some(making) = making.unwrap() else {
                    continue;
                };
                let out = in_parts(making, size, &parts(n));
                assert!(out == planar(size, &want), "{first:?} {n}");
            }
        }
    }
}

#[test]
fn a_picture_that_lacks_samples_where_it_lies_is_refused() {
    let (size, scene) = ([33, 12], waves(3));
    let whole = Apart::new(size, &woven(size, [0, 1], &scene), 0);
    let mut deinterlacer = Deinterlacer::new(&Limits::default());
    let now = whole.lying();
    assert!(
        deinterlacer
            .lying((&now, First::Top), Near::Alone, false)
            .is_ok()
    );
    for (plane, field) in (0..3).flat_map(|plane| [(plane, 0), (plane, 1)]) {
        let mut short = whole.lying();
        let samples = &mut short.planes[plane].samples[field];
        *samples = &samples[..samples.len() - 1];
        for (now, near) in [(&short, Near::Alone), (&now, Near::Before(&short))] {
            let refused = deinterlacer.lying((now, First::Top), near, false);
            assert!(refused.is_err(), "{plane} {field}");
        }
        assert!(plane > 0 || deinterlacer.alike_lying([&now, &short], None).is_err());
    }
    let smaller = Lying {
        size: [32, 12],
        ..now
    };
    assert!(
        deinterlacer
            .lying((&now, First::Top), Near::After(&smaller), false)
            .is_err()
    );
}
