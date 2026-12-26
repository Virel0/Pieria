use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::*;
use crate::decode::{Step, Stream, hevc};

/// Processing told apart by its output size.
fn sized(width: u32) -> Process {
    Process {
        size: Some([width, 64]),
        ..Process::default()
    }
}

#[test]
fn each_picture_has_the_processing_given_for_its_units() {
    let mut given = Processes::default();
    assert_eq!(given.of(Some(3)), None);
    given.set(None, sized(1));
    given.set(Some(4), sized(2));
    given.set(Some(5), sized(2));
    given.set(Some(9), sized(3));
    let of = |tag: Option<u64>| given.of(tag).and_then(|p| p.size).map(|[w, _]| w);
    let tags = [None, Some(0), Some(3), Some(4), Some(8), Some(9), Some(99)];
    assert_eq!(tags.map(of), [1, 1, 1, 2, 2, 3, 3].map(Some));
}

#[test]
fn processing_given_again_for_the_same_units_replaces_what_they_had() {
    let mut given = Processes::default();
    given.set(Some(1), sized(1));
    given.set(Some(2), sized(2));
    given.set(Some(2), sized(3));
    assert_eq!(
        [1, 2].map(|t| given.of(Some(t))),
        [1, 3].map(|w| Some(sized(w)))
    );
    // Untagged, the last given is every picture's.
    let mut untagged = Processes::default();
    untagged.set(None, sized(1));
    untagged.set(None, sized(2));
    assert_eq!(untagged.of(None), Some(sized(2)));
}

#[test]
fn a_change_with_every_picture_keeps_only_the_last_ones() {
    let mut given = Processes::default();
    (0..1000).for_each(|t| given.set(Some(t), sized(t as u32)));
    assert_eq!(given.0.len(), MAX_CHANGES);
    assert_eq!(given.of(Some(999)), Some(sized(999)));
    assert_eq!(given.of(Some(960)), Some(sized(960)));
    assert_eq!(given.of(Some(0)), Some(sized(936)));
}

/// The processing each picture a front end puts out would get, by its width, and how many are put
/// out only after the second sequence's was given. `units` are tagged by the sequence they're in,
/// told by `starts` from a unit's first byte.
fn shown<J>(
    units: &[&[u8]],
    starts: fn(u8) -> bool,
    mut push: impl FnMut(Option<&[u8]>, Option<u64>, &mut Vec<Step<J>>),
) -> (Vec<u32>, usize) {
    let (mut given, mut sequences, mut late) = (Processes::default(), 0, 0);
    let mut widths = Vec::new();
    for unit in units.iter().map(|u| Some(*u)).chain([None]) {
        if unit.is_some_and(|u| starts(u[0])) {
            sequences += 1;
            given.set(Some(sequences), sized(sequences as u32));
        }
        let mut steps = Vec::new();
        push(unit, Some(sequences), &mut steps);
        for step in steps {
            if let Step::Output { tag, .. } = step {
                let width = given.of(tag).and_then(|p| p.size).unwrap()[0];
                late += usize::from(u64::from(width) < sequences);
                widths.push(width);
            }
        }
    }
    (widths, late)
}

/// The front ends Vulkan Video's decoders take pictures from, over two sequences joined: the
/// first one's last pictures come out after the second one's processing is given, and each
/// picture's tag still finds its own.
#[test]
fn the_front_ends_tags_find_each_pictures_own_sequence() {
    let read = |name: &str| {
        let files = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../pieria-cli/tests/files/joined/"
        );
        std::fs::read(format!("{files}{name}")).unwrap()
    };
    let expected = [[1_u32; 9], [2; 9]].concat();
    let limits = Limits::default();
    let data = read("h264-colour-change-96x64.h264");
    let mut h264 = Stream::new(&limits);
    let (widths, late) = shown(
        &annex_b(&data),
        |b| b & 0x1F == 7,
        |unit, tag, steps| {
            h264.set_tag(tag);
            match unit {
                Some(unit) => h264.push(unit, steps).unwrap(),
                None => h264.finish(steps),
            }
        },
    );
    assert_eq!(widths, expected);
    assert!(late > 0, "no H.264 picture waited");
    let data = read("hevc-colour-change-96x64.h265");
    let mut h265 = hevc::Stream::new(&limits);
    let (widths, late) = shown(
        &annex_b(&data),
        |b| (b >> 1) & 0x3F == 32,
        |unit, tag, steps| {
            h265.set_tag(tag);
            match unit {
                Some(unit) => h265.push(unit, steps).unwrap(),
                None => h265.finish(steps),
            }
        },
    );
    assert_eq!(widths, expected);
    assert!(late > 0, "no H.265 picture waited");
}
