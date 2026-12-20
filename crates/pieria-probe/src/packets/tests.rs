use std::ops::ControlFlow;

use pieria_core::Limits;

use super::reading::{Raw, Reading};
use super::{End, Interval};

/// Frames of 40 ms in closed groups of six, a keyframe first, each group stored in the order
/// 0, 3, 1, 2, 5, 4 as an encoder with B-frames between references stores them.
fn stored(frames: i64) -> Vec<Raw> {
    const ORDER: [i64; 6] = [0, 3, 1, 2, 5, 4];
    (0..frames)
        .map(|n| {
            let shown = n / 6 * 6 + ORDER[(n % 6) as usize];
            Raw {
                pts: Some(shown * 40_000_000),
                dts: None,
                key: n % 6 == 0,
            }
        })
        .collect()
}

fn run(interval: Interval, from_start: bool, packets: &[Raw]) -> Reading {
    let mut reading = Reading::new(interval, 2, from_start, Limits::default());
    for &p in packets {
        if reading.push(p).unwrap().is_break() {
            break;
        }
    }
    reading.finish().unwrap();
    reading
}

#[test]
fn starts_at_the_keyframe_at_or_before_the_start() {
    let at = |ms: i64, n| Interval {
        start_ns: Some(ms * 1_000_000),
        end: End::Packets(n),
    };
    for (start, first) in [
        (0, 0),
        (230, 0),
        (240, 240),
        (470, 240),
        (-50, 0),
        (9_000, 960),
    ] {
        let packets = run(at(start, 1), true, &stored(30)).into_packets(None);
        assert_eq!(packets.len(), 1, "{start}");
        assert_eq!(packets[0].pts_ns, Some(first * 1_000_000), "{start}");
        assert!(packets[0].keyframe);
    }
}

#[test]
fn ends_before_the_first_packet_it_doesnt_take_in() {
    let all = stored(30);
    let shown = |r: Reading| -> Vec<i64> {
        r.into_packets(None)
            .iter()
            .map(|p| p.pts_ns.unwrap() / 1_000_000)
            .collect()
    };
    let between = Interval {
        start_ns: Some(250_000_000),
        end: End::At(400_000_000),
    };
    assert_eq!(shown(run(between, true, &all)), [240, 360, 280, 320]);
    let after = Interval {
        start_ns: Some(240_000_000),
        end: End::After(120_000_000),
    };
    assert_eq!(shown(run(after, true, &all)), [240]);
    let whole = Interval {
        start_ns: None,
        end: End::Open,
    };
    assert_eq!(run(whole, true, &all).len(), 30);
}

#[test]
fn works_decode_times_out_from_the_order_shown() {
    let interval = Interval {
        start_ns: Some(240_000_000),
        end: End::Packets(6),
    };
    let packets = run(interval, true, &stored(30)).into_packets(Some((2, Some(40_000_000))));
    let decoded: Vec<i64> = packets
        .iter()
        .map(|p| p.dts_ns.unwrap() / 1_000_000)
        .collect();
    // Two frames before the first shown, then each frame's time in the order shown.
    assert_eq!(decoded, [160, 200, 240, 280, 320, 360]);
}

#[test]
fn says_when_a_reading_began_after_the_keyframe_it_needs() {
    let interval = Interval {
        start_ns: Some(300_000_000),
        end: End::Packets(1),
    };
    // From the eighth frame on: its first keyframe, at 480 ms, is past the start.
    let late = run(interval, false, &stored(30)[7..]);
    assert!(late.too_late);
    // From the stream's start that same keyframe would begin it, there being none before.
    let mut reading = Reading::new(interval, 0, false, Limits::default());
    assert_eq!(
        reading.push(stored(1)[0]).unwrap(),
        ControlFlow::Continue(())
    );
}

/// Frames of 40 ms decoded as they're shown, a keyframe at the times `keys` gives in ms.
fn in_order(frames: i64, keys: &[i64]) -> Vec<Raw> {
    (0..frames)
        .map(|n| Raw {
            pts: Some(n * 40_000_000),
            dts: Some(n * 40_000_000),
            key: keys.contains(&(n * 40)),
        })
        .collect()
}

/// How many of `packets` `reading` takes before it says to stop.
fn taken(reading: &mut Reading, packets: &[Raw]) -> usize {
    let mut n = 0;
    for &p in packets {
        n += 1;
        if reading.push(p).unwrap().is_break() {
            break;
        }
    }
    reading.finish().unwrap();
    n
}

#[test]
fn stops_at_the_first_packet_decoded_after_the_start() {
    let interval = Interval {
        start_ns: Some(400_000_000),
        end: End::Packets(1),
    };
    let new =
        |from_start| Reading::new(interval, 0, from_start, Limits::default()).shown_after_decoded();
    // Read from 200 ms in, with no keyframe after 0: too late, known at the 440 ms frame, not
    // at the stream's end.
    let all = in_order(100, &[0]);
    let mut late = new(false);
    assert_eq!(taken(&mut late, &all[5..]), 7);
    assert!(late.too_late);
    // From the start: the keyframe at 0 begins it, known at the 440 ms frame too.
    let mut whole = new(true);
    assert_eq!(taken(&mut whole, &all), 12);
    let packets = whole.into_packets(None);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].pts_ns, Some(0));
    // Without the rule, as for containers that may show a packet before decoding it, the
    // reading goes on to the stream's end.
    let mut open = Reading::new(interval, 0, true, Limits::default());
    assert_eq!(taken(&mut open, &all), 100);
}
