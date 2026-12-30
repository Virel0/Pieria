#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

const I: u8 = 0;
const P: u8 = 1;
const B: u8 = 2;

/// The start of a picture of the type `kind`, coded, and `n` to tell it by.
fn picture(kind: u8, n: u8) -> Vec<u8> {
    vec![0, 0, 1, 0xB6, kind << 6 | 0x10, 0x7F, n]
}

fn order() -> VfwOrder {
    VfwOrder {
        packed: Unpacker::new(&[]),
        places: 0,
        last: None,
        group: Vec::new(),
    }
}

/// The frames' numbers and presentation times, from their timestamps and types in the file.
fn shown(frames: &[(i64, Vec<u8>)]) -> Vec<(u8, i64)> {
    let mut order = order();
    let mut out = Vec::new();
    for (at, data) in frames {
        out.extend(order.take(*at, false, data.clone()));
    }
    out.extend(order.finish());
    out.iter()
        .map(|s| (*s.data.last().unwrap(), s.pts))
        .collect()
}

#[test]
fn decoding_times_become_presentation_times() {
    let at = |t: i64, kind, n| (t * 40, picture(kind, n));
    let frames = [
        at(0, I, 0),
        at(1, P, 3),
        at(2, B, 1),
        at(3, B, 2),
        at(4, P, 4),
        at(5, I, 6),
        at(6, B, 5),
    ];
    let want = [
        (0, 0),
        (3, 120),
        (1, 40),
        (2, 80),
        (4, 160),
        (6, 240),
        (5, 200),
    ];
    assert_eq!(shown(&frames), want);
}

#[test]
fn presentation_times_stay() {
    let at = |t: i64, kind, n| (t * 40, picture(kind, n));
    let frames = [
        at(0, I, 0),
        at(3, P, 3),
        at(1, B, 1),
        at(2, B, 2),
        at(4, P, 4),
    ];
    let want = [(0, 0), (3, 120), (1, 40), (2, 80), (4, 160)];
    assert_eq!(shown(&frames), want);
}

#[test]
fn a_packed_chunk_is_taken_apart() {
    // The second chunk holds two, and the last pair has no chunk after it to stand in.
    let two = |a: Vec<u8>, b: Vec<u8>| [a, b].concat();
    let frames = [
        (0, picture(I, 0)),
        (40, two(picture(P, 3), picture(B, 1))),
        (80, picture(B, 2)),
        (120, Vec::new()),
        (160, two(picture(P, 5), picture(B, 4))),
    ];
    let want = [(0, 0), (3, 120), (1, 40), (2, 80), (5, 200), (4, 160)];
    assert_eq!(shown(&frames), want);
}

#[test]
fn a_run_of_b_frames_is_not_held_without_end() {
    let mut order = order();
    for n in 0..1000 {
        order.take(n, false, picture(B, 0));
        assert!(order.group.len() <= MOST);
    }
}
