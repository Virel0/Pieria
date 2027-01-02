use std::cell::Cell;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_deinterlace::{Deinterlacer, First, Near, Shape};
use pieria_gpu::decode::Frame;

use super::*;

const SIZE: [u32; 2] = [48, 32];

/// Interlaced picture `n`: a slope that moves by 3 samples a field.
fn picture(n: usize) -> Vec<u8> {
    let [w, h] = SIZE.map(|side| side as usize);
    let at = |x: usize, y: usize| ((x + 3 * (2 * n + y % 2)) * 9 % 200 + 20) as u8;
    let luma = (0..h).flat_map(|y| (0..w).map(move |x| at(x, y)));
    luma.chain(std::iter::repeat_n(128, w * h / 2)).collect()
}

/// The samples of a frame handed on.
fn data<'a>(frame: &Frame<'a>, samples: &'a Samples<'_>) -> &'a [u8] {
    match samples {
        Samples::Decoded(_) => frame.data,
        Samples::Made(made) => made,
        Samples::Making(_) => panic!("made of a copy"),
    }
}

/// What is handed on of pictures with these first fields, each of 40 ms, in segments that start at
/// `starts` in milliseconds; the first is picture `from`.
fn run(firsts: &[Option<First>], starts: &[i64], from: usize) -> Vec<(u64, Vec<u8>)> {
    let pictures = firsts.iter().enumerate();
    let pictures: Vec<_> = pictures.map(|(n, first)| (*first, picture(n))).collect();
    handed_on(&pictures, starts, from)
}

/// The same of any pictures, each given with its first field.
fn handed_on(
    pictures: &[(Option<First>, Vec<u8>)],
    starts: &[i64],
    from: usize,
) -> Vec<(u64, Vec<u8>)> {
    shown(pictures, starts, from, |tag| tag as i64 * 40)
}

/// The same, a picture being shown at `ms` of its tag.
fn shown(
    pictures: &[(Option<First>, Vec<u8>)],
    starts: &[i64],
    from: usize,
    ms: fn(u64) -> i64,
) -> Vec<(u64, Vec<u8>)> {
    let fields = Fields::default();
    let starts = starts.iter().map(|ms| ms * 1_000_000).collect();
    let mut stage = Deinterlacing::new(Rc::clone(&fields), starts, &Limits::default());
    stage.set_times(Box::new(move |tag| Some(ms(tag?) * 1_000_000)));
    let mut got = Vec::new();
    let mut to = |frame: &Frame<'_>, samples: Samples<'_>| {
        got.push((frame.tag.unwrap(), data(frame, &samples).to_vec()));
        Ok(())
    };
    for (n, (first, data)) in pictures.iter().enumerate().skip(from) {
        fields.set(*first);
        let frame = Frame {
            size: SIZE,
            data,
            order: n as i32,
            tag: Some(n as u64),
        };
        assert!(stage.picture((&frame, None), &mut to).is_ok());
    }
    assert!(stage.finish(&mut to).is_ok());
    got
}

fn made(n: usize, near: Near<&[u8]>) -> Vec<u8> {
    let (shape, mut out) = (
        Shape {
            size: SIZE,
            depth: 8,
        },
        Vec::new(),
    );
    let now = (&picture(n)[..], First::Top);
    let mut deinterlacer = Deinterlacer::new(&Limits::default());
    assert!(deinterlacer.picture(shape, now, near, &mut out).unwrap());
    out
}

#[test]
fn each_is_made_from_the_one_before_and_a_segments_first_from_the_one_after() {
    let got = run(&[Some(First::Top); 5], &[0, 120], 0);
    let want = [
        made(0, Near::After(&picture(1))),
        made(1, Near::Before(&picture(0))),
        made(2, Near::Before(&picture(1))),
        made(3, Near::After(&picture(4))),
        made(4, Near::Before(&picture(3))),
    ];
    assert!(got.into_iter().eq((0..).zip(want)));
}

#[test]
fn a_run_from_a_segment_makes_the_pictures_a_whole_run_does() {
    let top = Some(First::Top);
    for firsts in [[top; 6], [top, top, None, None, top, top]] {
        for start in 1..6 {
            let starts = [0, 40 * start as i64];
            let whole = run(&firsts, &starts, 0);
            assert_eq!(whole.len(), 6);
            assert!(run(&firsts, &starts, start) == whole[start..], "{start}");
        }
    }
}

#[test]
fn a_picture_shown_before_the_last_ones_segment_is_made_as_one_of_it() {
    let pictures: Vec<_> = (0..6).map(|n| (Some(First::Top), picture(n))).collect();
    let late = |tag| if tag == 4 { 100 } else { tag as i64 * 40 };
    let got = shown(&pictures, &[0, 120], 0, late);
    assert!(got == handed_on(&pictures, &[0, 120], 0));
}

#[test]
fn a_picture_alone_in_its_segment_is_made_from_itself() {
    let got = run(&[Some(First::Top); 3], &[0, 40, 80], 0);
    let want = (0..3).map(|n| (n as u64, made(n, Near::Alone)));
    assert!(got.into_iter().eq(want));
}

#[test]
fn whole_pictures_pass_as_they_are_and_in_order() {
    let firsts = [None, Some(First::Top), None, None, Some(First::Top)];
    let got = run(&firsts, &[0], 0);
    let want = [
        picture(0),
        made(1, Near::Before(&picture(0))),
        picture(2),
        picture(3),
        made(4, Near::Before(&picture(3))),
    ];
    assert!(got.into_iter().eq((0..).zip(want)));
}

#[test]
fn a_change_of_size_starts_anew() {
    let fields: Fields = Rc::new(Cell::new(Some(First::Top)));
    let mut stage = Deinterlacing::new(fields, vec![0], &Limits::default());
    let mut sizes = Vec::new();
    let mut to = |frame: &Frame<'_>, samples: Samples<'_>| {
        sizes.push((frame.size, data(frame, &samples).len()));
        Ok(())
    };
    for size in [[16, 16], [16, 16], [32, 16], [16, 16]] {
        let data = vec![90; size[0] as usize * 24];
        let frame = Frame {
            size,
            data: &data,
            order: 0,
            tag: None,
        };
        assert!(stage.picture((&frame, None), &mut to).is_ok());
    }
    assert!(stage.finish(&mut to).is_ok());
    let want = [[16, 16], [16, 16], [32, 16], [16, 16]].map(|s| (s, s[0] as usize * 24));
    assert_eq!(sizes, want);
}

/// Pictures with the top field first, these of [`picture`].
fn repeating(of: &[usize]) -> Vec<(Option<First>, Vec<u8>)> {
    of.iter().map(|&n| (Some(First::Top), picture(n))).collect()
}

#[test]
fn a_picture_that_repeats_the_one_before_is_made_as_that_was() {
    let mut pictures = repeating(&[0, 1, 1, 1, 2]);
    // Coding left the last of them a little off.
    pictures[3].1[100] ^= 1;
    let got = handed_on(&pictures, &[0], 0);
    let second = made(1, Near::Before(&picture(0)));
    assert!(got[1].1 == second && got[2].1 == second);
    let apart = got[3]
        .1
        .iter()
        .zip(&second)
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    assert!(apart <= Some(1), "{apart:?}");
    assert!(got[4].1 == made(2, Near::Before(&pictures[3].1)));
}

#[test]
fn a_segment_that_starts_with_repeats_is_made_from_the_picture_after_them() {
    let pictures = repeating(&[0, 1, 1, 1, 2, 3]);
    let want = made(1, Near::After(&picture(2)));
    for start in 1..3 {
        let starts = [0, 40 * start as i64];
        let whole = handed_on(&pictures, &starts, 0);
        assert!(whole.iter().map(|(n, _)| *n).eq(0..6));
        assert!(whole[start..4].iter().all(|(_, got)| *got == want));
        assert!(whole[4].1 == made(2, Near::Before(&picture(1))));
        assert!(handed_on(&pictures, &starts, start) == whole[start..]);
    }
}

#[test]
fn what_stands_still_keeps_all_its_lines_before_long() {
    let still = picture(1);
    for of in [vec![0, 1, 1, 1, 1, 1, 1, 2], vec![1, 1, 1, 1, 1, 1, 2]] {
        let got = handed_on(&repeating(&of), &[0], 0);
        assert!(got.iter().map(|(n, _)| *n).eq(0..of.len() as u64));
        assert!(
            got[of.len() - 3..of.len() - 1]
                .iter()
                .all(|(_, got)| *got == still)
        );
    }
}

/// Interlaced picture `n` of a gentler slope with a logo over it: strokes of a line each, `light` and still.
fn with_logo(n: usize, light: u8) -> Vec<u8> {
    let [w, h] = SIZE.map(|side| side as usize);
    let at = |x: usize, y: usize| (x + 3 * (2 * n + y % 2) + 40) as u8;
    let luma = (0..h).flat_map(|y| (0..w).map(move |x| at(x, y)));
    let chroma = std::iter::repeat_n(128, w * h / 2);
    let mut samples: Vec<u8> = luma.chain(chroma).collect();
    for y in [9, 12, 15, 18] {
        samples[y * w + 10..][..20].fill(light);
    }
    samples
}

/// How far the logo in `got` is from what it is, at its worst.
fn off(got: &[u8]) -> u8 {
    let w = SIZE[0] as usize;
    let lines = [9, 12, 15, 18].map(|y| &got[y * w + 10..][..20]);
    lines
        .iter()
        .flat_map(|line| line.iter())
        .map(|s| 235 - s)
        .max()
        .unwrap()
}

#[test]
fn a_logo_is_kept_once_it_has_stood_still_and_told_anew_in_each_segment() {
    let top = Some(First::Top);
    let mut pictures: Vec<_> = (0..12).map(|n| (top, with_logo(n, 235))).collect();
    let start = 6;
    // A picture that is whole may start a segment too.
    for (first, left) in [(top, 0..3), (None, 1..3)] {
        pictures[start].0 = first;
        let starts = [0, 40 * start as i64];
        let whole = handed_on(&pictures, &starts, 0);
        let off: Vec<u8> = whole.iter().map(|(_, got)| off(got)).collect();
        assert!(off[0] > 60 && off[start + left.start] > 60, "{off:?}");
        let mut later = off[3..start].iter().chain(&off[start + left.end..]);
        assert!(later.all(|&off| off == 0), "{off:?}");
        assert!(handed_on(&pictures, &starts, start) == whole[start..]);
    }
}

#[test]
fn a_repeat_says_nothing_of_what_stands_still() {
    let faint = |of: &[usize]| -> Vec<_> {
        let pictures = of.iter().map(|&n| (Some(First::Top), with_logo(n, 90)));
        pictures.collect()
    };
    let of = [0, 1, 1, 1, 2, 3];
    let got = handed_on(&faint(&of), &[0], 0);
    let want = handed_on(&faint(&[0, 1, 2, 3]), &[0], 0);
    for ((_, got), of) in got.iter().zip(of) {
        assert!(*got == want[of].1, "{of}");
    }
}
