use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream};

use super::plan::{Step, steps};
use crate::planes_in::{Given, Planes};
use crate::{Gop, Picture, Preset, Settings};

/// The pictures of a group in the order its steps code them, and in the order they
/// show them: a picture coded and shown at once counts in both.
fn orders(count: usize) -> (Vec<usize>, Vec<usize>) {
    let (mut coded, mut shown) = (Vec::new(), Vec::new());
    for step in steps(count) {
        match step {
            Step::Code { picture, leaf, .. } => {
                coded.push(picture);
                if leaf || count == 1 {
                    shown.push(picture);
                }
            }
            Step::Show { picture } => shown.push(picture),
        }
    }
    (coded, shown)
}

#[test]
fn a_group_codes_its_last_picture_first_and_shows_every_picture_in_order() {
    assert_eq!(orders(1), (vec![0], vec![0]));
    assert_eq!(orders(2), (vec![1, 0], vec![0, 1]));
    assert_eq!(orders(4), (vec![3, 1, 0, 2], vec![0, 1, 2, 3]));
    let (coded, shown) = orders(8);
    assert_eq!(coded, [7, 3, 1, 0, 2, 5, 4, 6]);
    assert_eq!(shown, [0, 1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn a_picture_between_is_coded_after_the_two_it_predicts_from() {
    for count in [2, 4, 8] {
        let mut coded = Vec::new();
        for step in steps(count) {
            let Step::Code {
                picture,
                last,
                back,
                ..
            } = step
            else {
                continue;
            };
            assert!(last.is_none_or(|l| l < picture && coded.contains(&l)));
            assert!(back.is_none_or(|b| b > picture && coded.contains(&b)));
            coded.push(picture);
        }
        assert_eq!(coded.len(), count);
    }
}

/// A sequence of 16 × 16 pictures in groups of two.
fn sequence() -> Gop {
    let settings = Settings {
        width: 16,
        height: 16,
        bit_depth: 8,
        quantizer: 100,
    };
    Gop::new(settings, 30, &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_between(2)
}

/// The units a picture of `value` gives.
fn push(gop: &mut Gop, value: u16) -> Vec<Vec<u8>> {
    let (y, c) = (vec![value; 256], vec![128; 64]);
    let (y, u, v) = (&y[..], &c[..], &c[..]);
    let units = gop.push(&Picture { y, u, v }).unwrap();
    units.into_iter().map(|unit| unit.data).collect()
}

#[test]
fn a_picture_refused_changes_nothing() {
    let run = |bad: bool| {
        let mut gop = sequence();
        let mut out = Vec::new();
        for value in 0..12 {
            out.extend(push(&mut gop, 90 + value));
            // A key picture due too, which would end the group in hand.
            if value == 6 {
                gop.start_group();
            }
            let (short, deep, c) = ([0; 3], [256; 256], [128; 64]);
            for y in [&short[..], &deep[..]].into_iter().filter(|_| bad) {
                let (u, v) = (&c[..], &c[..]);
                assert!(gop.push(&Picture { y, u, v }).is_err());
            }
        }
        out.extend(gop.flush().unwrap().into_iter().map(|unit| unit.data));
        out
    };
    let fine = run(false);
    assert_eq!(fine.len(), 12);
    assert!(run(true) == fine);
}

#[test]
fn a_group_that_fails_is_dropped_and_a_key_frame_follows() {
    for waiting in [1, 2, 3] {
        let mut gop = sequence();
        for value in 0..waiting {
            push(&mut gop, 90 + value);
        }
        let lacking = Given::Own(Planes::new(8));
        gop.between.held.push(lacking);
        assert!(gop.flush().is_err());
        assert!(gop.flush().unwrap().is_empty());
        let units: Vec<_> = (0..5).flat_map(|n| push(&mut gop, 100 + n)).collect();
        let mut reader = Stream::new();
        let first = reader.temporal_unit(&units[0], &Limits::default());
        assert_eq!(first.unwrap()[0].header.frame_type, FrameType::Key);
        for unit in &units[1..] {
            reader.temporal_unit(unit, &Limits::default()).unwrap();
        }
        assert_eq!(units.len() + gop.flush().unwrap().len(), 5);
    }
}
