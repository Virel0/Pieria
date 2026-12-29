#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{PACKET, packet};

fn payloads(packet: &[u8], at: u64) -> Result<Vec<Payload<'_>>, Error> {
    head(packet, at, packet.len() as u32)?.payloads()
}

#[test]
fn counted_payloads_say_their_sizes() {
    let p = packet(&[(0x81, 7, 0, 3, 40, b"abc"), (2, 9, 10, 30, 80, b"defg")]);
    let found = payloads(&p, 50).unwrap();
    let first = Payload {
        number: 1,
        keyframe: true,
        frame: 7,
        offset: 0,
        whole: Some((3, 3140)),
        data: b"abc",
    };
    let second = Payload {
        number: 2,
        keyframe: false,
        frame: 9,
        offset: 10,
        whole: Some((30, 3180)),
        data: b"defg",
    };
    assert_eq!(found, [first, second]);
}

/// `value` in as many bytes as the bits `width` say.
fn wide(value: u32, width: u8) -> Vec<u8> {
    let size = [0, 1, 2, 4][usize::from(width)];
    value.to_le_bytes()[..size].to_vec()
}

/// The widths of a packet's fields, as bits: its size, the field nobody reads, the unused bytes'
/// number, a payload's frame number, offset, count of the bytes after it, and data's size.
type Widths = [u8; 7];

/// A packet of 60 bytes that starts with `start` and holds one part, `abc`, of a frame of 9 bytes,
/// counted where its size has a width.
fn laid_out(start: &[u8], [size, other, unused, frame, offset, extra, length]: Widths) -> Vec<u8> {
    let mut b = [&[1], &*wide(7, frame), &wide(5, offset), &wide(8, extra)].concat();
    b.extend([9, 0, 0, 0, 40, 0, 0, 0]);
    b.extend(wide(3, length));
    b.extend(b"abc");
    let counted = if length > 0 {
        vec![length << 6 | 1]
    } else {
        vec![]
    };
    let layout = u8::from(length > 0) | other << 1 | unused << 3 | size << 5;
    let head = [
        start,
        &[layout, extra | offset << 2 | frame << 4],
        &wide(60, size),
        &wide(0x33, other),
    ]
    .concat();
    let unused_size = wide(0, unused).len();
    let left = 60 - head.len() - unused_size - 6 - counted.len() - b.len();
    let mut p = [head, wide(left as u32, unused), vec![0; 6], counted, b].concat();
    p.resize(60, 0);
    p
}

#[test]
fn every_field_can_have_every_width() {
    let usual: Widths = [0, 0, 1, 1, 3, 1, 2];
    for (place, widths) in [
        (0, 0..4),
        (1, 0..4),
        (2, 1..4),
        (3, 0..4),
        (4, 1..4),
        (5, 1..4),
        (6, 0..4),
    ] {
        for width in widths {
            let mut all = usual;
            all[place] = width;
            for start in [&[0x82, 0, 0][..], &[], &[0x81, 9]] {
                let p = laid_out(start, all);
                let found = payloads(&p, 0).unwrap();
                let part = Payload {
                    number: 1,
                    keyframe: false,
                    // A field of no width stands for 0.
                    frame: if all[3] == 0 { 0 } else { 7 },
                    offset: 5,
                    whole: Some((9, 40)),
                    data: b"abc",
                };
                assert_eq!(found, [part], "{all:?} {start:?}");
            }
        }
    }
}

#[test]
fn a_packet_can_say_its_size() {
    // It's in 60 of the 100 bytes that could be a packet's.
    let mut p = laid_out(&[], [2, 0, 1, 1, 3, 1, 2]);
    p.resize(100, 0xFF);
    let found = head(&p, 0, 100).unwrap();
    assert_eq!(found.size, 60);
    assert_eq!(found.payloads().unwrap()[0].data, b"abc");
    // More than the most a packet takes, and nothing.
    for size in [101, 0] {
        p[2] = size;
        assert!(matches!(head(&p, 0, 100), Err(Error::Invalid { .. })));
    }
}

/// A counted payload of stream 1 whose offset is `offset`, then `extra`, a count and as many
/// bytes, and `data`.
fn with_extra(offset: u32, extra: &[u8], data: &[u8]) -> Vec<u8> {
    let mut p = packet(&[]);
    p[12] = 0x81;
    let mut b = vec![1, 0];
    b.extend(offset.to_le_bytes());
    b.extend(extra);
    b.extend((data.len() as u16).to_le_bytes());
    b.extend(data);
    p[13..13 + b.len()].copy_from_slice(&b);
    p[5] = (PACKET - 13 - b.len()) as u8;
    p
}

#[test]
fn bytes_after_a_frames_time_are_passed_over() {
    let p = with_extra(0, &[10, 3, 0, 0, 0, 40, 0, 0, 0, 0xEE, 0xEE], b"abc");
    let found = payloads(&p, 0).unwrap();
    assert_eq!(
        (found[0].whole, found[0].data),
        (Some((3, 40)), &b"abc"[..])
    );
}

#[test]
fn a_part_after_the_first_can_leave_out_its_frames_size() {
    let found = with_extra(5, &[0], b"abc");
    let found = payloads(&found, 0).unwrap();
    assert_eq!((found[0].offset, found[0].whole), (5, None));
    let first = with_extra(0, &[0], b"abc");
    assert!(matches!(
        payloads(&first, 0),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn a_payload_can_hold_several_frames() {
    // The time is where the offset would be, and the next is 5 ms later.
    let p = with_extra(3200, &[1, 5], b"\x03abc\x02de\x00\x01f");
    let found = payloads(&p, 0).unwrap();
    let told: Vec<_> = found.iter().map(|p| (p.offset, p.whole, p.data)).collect();
    // A size of 0 ends them.
    let expected = [
        (0, Some((3, 3200)), &b"abc"[..]),
        (0, Some((2, 3205)), b"de"),
    ];
    assert_eq!(told, expected);
    let long = with_extra(3200, &[1, 5], b"\x03ab");
    assert!(matches!(payloads(&long, 0), Err(Error::Truncated { .. })));
}

#[test]
fn layouts_not_seen_are_refused() {
    let good = packet(&[(1, 0, 0, 1, 0, b"a")]);
    assert!(payloads(&good, 0).is_ok());
    // The start, the sizes' width, and how many bytes follow the payload's offset.
    for (at, value) in [(0, 0xA2), (0, 0xC2), (12, 0x01), (19, 2), (19, 7), (19, 0)] {
        let mut p = good.clone();
        p[at] = value;
        assert!(
            matches!(payloads(&p, 0), Err(Error::Unsupported { .. })),
            "{at} {value}"
        );
    }
}

#[test]
fn sizes_past_the_packets_end_are_refused() {
    let mut p = packet(&[(1, 0, 0, 1, 0, b"a")]);
    p[5] = PACKET as u8;
    assert!(matches!(payloads(&p, 0), Err(Error::Invalid { .. })));
    let mut p = packet(&[(1, 0, 0, 1, 0, b"a")]);
    p[13 + 15] = 2;
    assert!(matches!(payloads(&p, 0), Err(Error::Truncated { .. })));
}
