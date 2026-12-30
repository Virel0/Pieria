#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// The layer header of a 64x48 encode of ffmpeg's at 25 frames a second.
const LAYER: [u8; 18] = [
    0, 0, 1, 0x20, 0, 0xC4, 0xA5, 0x88, 0, 0xCD, 0x16, 0x84, 0x48, 0x14, 0x43, 0, 0, 0,
];

const I: u8 = 0;
const P: u8 = 1;
const B: u8 = 2;

/// A picture's header and three bytes, `n` telling it from the others: of the type `kind`, shown on
/// a whole second, and coded or left out.
fn picture(kind: u8, coded: bool, n: u8) -> Vec<u8> {
    // The type, no second gone by, a marker, 5 bits of time, a marker, and whether it's coded.
    let bits = u16::from(kind) << 14 | 1 << 12 | 1 << 6 | u16::from(coded) << 5 | 0x1F;
    [&[0, 0, 1, 0xB6][..], &bits.to_be_bytes(), &[n]].concat()
}

/// The frames `u` gives for `chunks`, each with its decode time, by number.
fn unpacked(u: &mut Unpacker, chunks: &[(u64, Vec<u8>)]) -> Vec<(u64, u8)> {
    let mut out: Vec<Unpacked> = Vec::new();
    for (at, chunk) in chunks {
        out.extend(u.take(*at, chunk.clone(), false));
    }
    out.extend(u.finish());
    let number = |u: Unpacked| (u.decode, *u.data.last().unwrap());
    out.into_iter().map(number).collect()
}

#[test]
fn b_frames_are_shown_before_the_reference_decoded_before_them() {
    let mut order = Mpeg4Order::default();
    let mut shown = Vec::new();
    for (at, kind) in [I, P, B, B, P, P, B, I, B].into_iter().enumerate() {
        shown.extend(order.push(at as u64, &picture(kind, true, 0)));
    }
    shown.extend(order.finish());
    assert_eq!(
        shown,
        [
            (0, 0),
            (2, 1),
            (3, 2),
            (1, 3),
            (4, 4),
            (6, 5),
            (5, 6),
            (8, 7),
            (7, 8)
        ]
    );
}

#[test]
fn frames_dropped_leave_the_last_one_before_them_on_screen() {
    let mut order = Mpeg4Order::default();
    let mut shown = Vec::new();
    // Three dropped after the second reference frame, before the B-frame of the third.
    for (at, kind) in [(0, I), (1, P), (2, B), (3, P), (7, B), (8, P)] {
        shown.extend(order.push(at, &picture(kind, true, 0)));
    }
    shown.extend(order.finish());
    assert_eq!(shown, [(0, 0), (2, 1), (1, 2), (7, 6), (3, 7), (8, 8)]);
}

#[test]
fn packed_frames_take_the_places_of_the_chunks_that_stand_in_for_them() {
    let two = |a, b| [a, b].concat();
    let chunks = [
        (0, picture(I, true, 0)),
        (1, two(picture(P, true, 1), picture(B, true, 2))),
        (2, picture(B, true, 3)),
        (3, picture(P, false, 99)),
        (4, two(picture(P, true, 4), picture(B, true, 5))),
        (5, picture(P, false, 99)),
        (6, picture(P, true, 6)),
        // One left out alone stays where it is.
        (7, picture(P, false, 7)),
    ];
    let expected: Vec<(u64, u8)> = (0..8).map(|n| (n, n as u8)).collect();
    assert_eq!(unpacked(&mut Unpacker::new(&LAYER), &chunks), expected);
    // Without the layer's header, which says how long a picture's time is, no picture is told to be
    // left out: the first chunk's gives it here.
    let mut first = chunks.clone();
    first[0].1.splice(0..0, LAYER);
    assert_eq!(unpacked(&mut Unpacker::new(&[]), &first), expected);
}

#[test]
fn packed_frames_take_the_places_of_empty_chunks_and_go_on_past_the_end() {
    let two = |a, b| [a, b].concat();
    // Chunks 2 and 3 have no bytes, so they never come.
    let chunks = [
        (1, two(picture(P, true, 1), picture(B, true, 2))),
        (4, two(picture(P, true, 4), picture(B, true, 5))),
    ];
    assert_eq!(
        unpacked(&mut Unpacker::new(&LAYER), &chunks),
        [(1, 1), (2, 2), (4, 4), (5, 5)]
    );
}

#[test]
fn a_keyframe_packed_with_others_is_still_one() {
    let mut u = Unpacker::new(&LAYER);
    let chunk = [
        picture(I, true, 0),
        picture(B, true, 1),
        picture(I, true, 2),
    ]
    .concat();
    let mut out = u.take(0, chunk, true);
    out.extend(u.finish());
    assert_eq!(
        out.iter().map(|f| f.keyframe).collect::<Vec<_>>(),
        [true, false, true]
    );
}

#[test]
fn chunks_that_all_hold_several_frames_dont_pile_up() {
    let mut u = Unpacker::new(&LAYER);
    let chunk = [
        picture(P, true, 1),
        picture(B, true, 2),
        picture(B, true, 3),
    ]
    .concat();
    for at in 0..1000 {
        u.take(at, chunk.clone(), false);
        assert!(u.waiting.len() <= MOST_WAITING + 2);
    }
}

#[test]
fn says_how_many_frames_wait_and_what_stands_in_for_them() {
    let mut u = Unpacker::new(&LAYER);
    u.take(0, picture(I, true, 0), true);
    assert_eq!(u.waiting(), 0);
    u.take(
        1,
        [picture(P, true, 1), picture(B, true, 2)].concat(),
        false,
    );
    assert_eq!(u.waiting(), 1);
    assert!(u.stands_in(&picture(P, false, 3)));
    assert!(!u.stands_in(&picture(P, true, 3)));
    u.take(2, picture(P, false, 3), false);
    assert_eq!(u.waiting(), 0);
}
