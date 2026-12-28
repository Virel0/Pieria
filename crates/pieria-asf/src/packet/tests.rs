#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{PACKET, packet};

#[test]
fn counted_payloads_say_their_sizes() {
    let p = packet(&[(0x81, 7, 0, 3, 40, b"abc"), (2, 9, 10, 30, 80, b"defg")]);
    let found = payloads(&p, 50).unwrap();
    let first = Payload {
        number: 1,
        keyframe: true,
        frame: 7,
        offset: 0,
        size: 3,
        time: 3140,
        data: b"abc",
    };
    let second = Payload {
        number: 2,
        keyframe: false,
        frame: 9,
        offset: 10,
        size: 30,
        time: 3180,
        data: b"defg",
    };
    assert_eq!(found, [first, second]);
}

/// A packet of one payload that isn't counted, its data `data`, with `unused` bytes after it.
fn alone(layout: u8, data: &[u8], unused: u8) -> Vec<u8> {
    let mut p = vec![0x82, 0, 0, layout, 0x5D];
    if layout & UNUSED_U8 != 0 {
        p.push(unused);
    }
    p.extend([0; 6]);
    p.extend([1, 0, 0, 0, 0, 0, 8, 3, 0, 0, 0, 0, 0, 0, 0]);
    p.extend(data);
    p.resize(p.len() + usize::from(unused), 0);
    p
}

#[test]
fn a_payload_alone_runs_to_the_unused_bytes() {
    assert_eq!(payloads(&alone(0, b"abc", 0), 0).unwrap()[0].data, b"abc");
    let with_unused = alone(8, b"abc", 9);
    assert_eq!(payloads(&with_unused, 0).unwrap()[0].data, b"abc");
}

#[test]
fn layouts_not_seen_are_refused() {
    let good = packet(&[(1, 0, 0, 1, 0, b"a")]);
    assert!(payloads(&good, 0).is_ok());
    // The start, the layout, the fields' layout, the sizes' layout, and the payload's own.
    for (at, value) in [(0, 0x81), (1, 1), (3, 0x49), (4, 0x5C), (12, 0x41), (19, 1)] {
        let mut p = good.clone();
        p[at] = value;
        assert!(
            matches!(payloads(&p, 0), Err(Error::Unsupported { .. })),
            "{at}"
        );
    }
    // Two bytes of unused size were seen only beside a count.
    assert!(matches!(
        payloads(&alone(0x10, b"abc", 0), 0),
        Err(Error::Unsupported { .. })
    ));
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
