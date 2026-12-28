use pieria_core::Limits;

use super::*;
use crate::look::Look;
use crate::params::Shape;

/// The tone of a picture of 128x128 whose luma and chroma `of` gives by place, of `depth` bits.
fn tone(depth: u8, of: impl Fn(usize, usize) -> [u16; 3]) -> (Tone, Source<u16>) {
    let shape = Shape::new([128, 128], depth, [25, 1], 3, &Limits::default()).unwrap();
    let bytes = |v: u16| (v << (16 - u16::from(depth))).to_le_bytes();
    let at = (0..128).flat_map(|y| (0..128).map(move |x| (x, y)));
    let y: Vec<u8> = at.flat_map(|(x, y)| bytes(of(x, y)[0])).collect();
    let at = (0..64).flat_map(|y| (0..64).map(move |x| (2 * x, 2 * y)));
    let uv = at.flat_map(|(x, y)| [bytes(of(x, y)[1]), bytes(of(x, y)[2])].concat());
    let source = Source::<u16>::new(&shape, &y, &uv.collect::<Vec<u8>>());
    let look = Look::new(&source, u32::from(depth), None, true);
    (Tone::new(&look.half, &source, u32::from(depth)), source)
}

/// A pattern at ten bits, 200 to 800, and chroma near the middle.
fn pattern(x: usize, y: usize) -> [u16; 3] {
    let v = (x / 5 * 37 + y / 3 * 53) as u16 % 600;
    [200 + v, 462 + v / 6, 562 - v / 6]
}

#[test]
fn a_fade_is_found_and_undone() {
    let (full, _) = tone(10, pattern);
    // To half the contrast, and half way to black.
    let dim = |x, y| {
        let [l, b, r] = pattern(x, y);
        [l / 2, 256 + b / 2, 256 + r / 2]
    };
    let (half, source) = tone(10, dim);
    let [luma, cb, cr] = half.weights(&full).unwrap();
    assert_eq!((luma.by, luma.down, luma.add), (32, 6, 0));
    for c in [cb, cr] {
        assert!((c.by - 32).abs() <= 1 && (c.add - 64).abs() <= 3, "{c:?}");
    }
    // Back up it takes twice the contrast, and the picture is found without the fade.
    let [up, ..] = full.weights(&half).unwrap();
    assert!((up.by - 128).abs() <= 1 && up.add.abs() <= 1, "{up:?}");
    let back = without(&source.planes[0], luma, 10);
    for (n, &v) in back.data.iter().enumerate() {
        let [l, ..] = pattern(n % 128, n / 128);
        assert!(l.abs_diff(v) <= 1);
    }
}

#[test]
fn what_is_no_fade_has_no_weights() {
    let (one, _) = tone(10, pattern);
    // The same, one a little further on, and one with nothing in common.
    let (moved, _) = tone(10, |x, y| pattern(x + 5, y + 3));
    let (other, _) = tone(10, |x, y| {
        pattern(y * 3 % 128, x * 7 % 128).map(|v| 1023 - v)
    });
    for to in [&one, &moved, &other] {
        assert!(to.weights(&one).is_none());
    }
}

#[test]
fn weights_stay_within_what_the_syntax_holds() {
    let flat = |v: u16| tone(10, move |_, _| [v, v, v]).0;
    let faint = |by: u16| tone(10, move |x, y| pattern(x, y).map(|v| 512 - 40 + v / by)).0;
    let all = [
        flat(0),
        flat(1023),
        faint(300),
        faint(8),
        tone(10, pattern).0,
    ];
    for (from, to) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))) {
        let Some(weights) = to.weights(from) else {
            continue;
        };
        for (p, w) in weights.iter().enumerate() {
            let one = 1 << w.down;
            assert!((one - 128..=one + 127).contains(&w.by), "{w:?}");
            assert!((-128..=127).contains(&w.add), "{w:?}");
            let sent = w.add - 128 + ((128 * w.by) >> w.down);
            assert!(p == 0 || (-512..=508).contains(&sent), "{w:?}");
        }
    }
}

#[test]
fn weighted_samples_are_the_standards() {
    // 8-265, at 14 bits: 300 of 10 bits is 4800.
    let weight = Weight {
        by: 96,
        down: 6,
        add: -10,
    };
    let mut out = [0; 4];
    weighted(&[4800, 0, 16_383, -500], weight, 10, &mut out);
    assert_eq!(out, [300 * 3 / 2 - 40, 0, 1023, 0]);
    // As without weights where they change nothing.
    let same = Weight {
        by: 64,
        down: 6,
        add: 0,
    };
    let from: Vec<i16> = (0..1200).map(|v| v * 15 - 900).collect();
    let (mut a, mut b) = (vec![0; 1200], vec![0; 1200]);
    weighted(&from, same, 8, &mut a);
    crate::inter::one(&from, 8, &mut b);
    assert_eq!(a, b);
}
