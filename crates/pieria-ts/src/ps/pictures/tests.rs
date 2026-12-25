use super::*;
use crate::testing::time_field;

/// Frames of 25 a second: 3,600 ticks each, 1,800 a field.
const SEQUENCE_25: [u8; 22] = [
    0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x13, 0xFF, 0xFF, 0xE0, 0x18, // 64x48, 25 a second
    0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00, // interlaced frames allowed
];

/// A picture of `kind` (1 I, 2 P, 3 B) at `reference` in its group, with `flags` for its coding
/// extension's bytes with the structure and the field flags, and a slice of `size` bytes.
fn picture(kind: u8, reference: u16, (structure, flags): (u8, u8), size: usize) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0, (reference >> 2) as u8];
    out.push((reference as u8 & 3) << 6 | kind << 3);
    out.extend_from_slice(&[0xFF, 0xF8]);
    out.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xFC | structure, flags, 0x80]);
    out.extend_from_slice(&[0, 0, 1, 1]);
    out.extend(std::iter::repeat_n(0x55, size));
    out
}

const FRAME: (u8, u8) = (3, 0x80);
/// Its first field shown again after its second.
const REPEATED: (u8, u8) = (3, 0x82);

/// A program stream of video cut into packets, each with the time given and its pack's clock
/// there too.
fn stream(packets: &[(Option<u64>, &[u8])]) -> Vec<u8> {
    let clocked = packets.iter().map(|&(pts, d)| (pts.unwrap_or(0), pts, d));
    packs(&clocked.collect::<Vec<_>>())
}

/// [`stream`], with each pack's clock before its packet's time.
fn packs(packets: &[(u64, Option<u64>, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(scr, pts, data) in packets {
        let bits = 1 << 46
            | (scr >> 30) << 43
            | 1 << 42
            | (scr >> 15 & 0x7FFF) << 27
            | 1 << 26
            | (scr & 0x7FFF) << 11
            | 1 << 10
            | 1;
        out.extend_from_slice(&[0, 0, 1, 0xBA]);
        out.extend_from_slice(&u64::to_be_bytes(bits)[2..]);
        out.extend_from_slice(&[1, 0x89, 0xC3, 0xF8]);
        let mut header = vec![0x80, 0, 0];
        if let Some(pts) = pts {
            header = vec![0x80, 0x80, 5];
            header.extend_from_slice(&time_field(0b0010, pts));
        }
        out.extend_from_slice(&[0, 0, 1, 0xE0]);
        out.extend_from_slice(&((header.len() + data.len()) as u16).to_be_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
    }
    out
}

fn pictures(data: &[u8]) -> Vec<Picture> {
    let limits = Limits::default();
    let ps = super::super::read(data, &limits).unwrap();
    let mut out = Vec::new();
    each_picture(data, &ps, 0x1E0, &limits, |p| {
        out.push(p);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// Each picture's time and whether it's a keyframe.
fn times(data: &[u8]) -> Vec<(Option<i64>, bool)> {
    pictures(data).iter().map(|p| (p.pts, p.keyframe)).collect()
}

#[test]
fn cuts_frames_wherever_the_packets_were_cut() {
    let first = [&SEQUENCE_25[..], &picture(1, 0, FRAME, 100)].concat();
    let second = picture(2, 1, FRAME, 50);
    let third = [
        &[0, 0, 1, 0xB8, 0, 8, 0, 0x40][..],
        &picture(1, 0, FRAME, 9),
    ]
    .concat();
    let all = [&first[..], &second, &third].concat();
    for size in [1, 2, 3, 5, 64, 200, all.len()] {
        // Nothing before the first header belongs to a frame.
        let junk = [0x55; 7];
        let mut packets: Vec<(Option<u64>, &[u8])> = vec![(None, &junk)];
        packets.extend(all.chunks(size).map(|c| (None, c)));
        let found = pictures(&stream(&packets));
        let data: Vec<_> = found.iter().map(|p| p.data.clone()).collect();
        assert_eq!(
            data,
            [first.clone(), second.clone(), third.clone()],
            "{size}"
        );
        let keys: Vec<_> = found.iter().map(|p| p.keyframe).collect();
        assert_eq!(keys, [true, false, true]);
        assert!(found.iter().all(|p| p.pts.is_none()));
    }
}

#[test]
fn a_time_is_the_first_picture_headers_in_its_packet() {
    let first = [&SEQUENCE_25[..], &picture(1, 0, FRAME, 40)].concat();
    let rest = [picture(2, 1, FRAME, 40), picture(2, 2, FRAME, 40)].concat();
    // The second packet starts within the first picture, whose time isn't in it.
    let (a, b) = first.split_at(50);
    let data = stream(&[(Some(9000), a), (Some(12_600), &[b, &rest].concat())]);
    assert_eq!(
        times(&data),
        [
            (Some(9000), true),
            (Some(12_600), false),
            (Some(16_200), false)
        ]
    );
}

#[test]
fn counts_times_in_the_order_frames_are_shown() {
    let group = |pts: [Option<u64>; 4]| {
        let coded = [
            [&SEQUENCE_25[..], &picture(1, 2, FRAME, 9)].concat(),
            picture(3, 0, FRAME, 9),
            picture(3, 1, FRAME, 9),
            picture(2, 3, FRAME, 9),
        ];
        let packets: Vec<_> = pts
            .into_iter()
            .zip(&coded)
            .map(|(t, c)| (t, &c[..]))
            .collect();
        let found: Vec<_> = times(&stream(&packets)).iter().map(|t| t.0).collect();
        found
    };
    let expected = [17_200, 10_000, 13_600, 20_800].map(Some);
    // The I-picture is shown after both B-pictures: any one time gives the others.
    for i in 0..4 {
        let mut pts = [None; 4];
        pts[i] = expected[i].map(|t: i64| t as u64);
        if i < 3 {
            assert_eq!(group(pts), expected, "{i}");
        } else {
            // Those before it were given already.
            assert_eq!(group(pts), [None, None, None, expected[3]]);
        }
    }
    assert_eq!(group([None; 4]), [None; 4]);
}

#[test]
fn counts_the_fields_a_frame_is_shown_for() {
    let coded = [
        [&SEQUENCE_25[..], &picture(1, 0, REPEATED, 9)].concat(),
        picture(2, 1, FRAME, 9),
        // Two fields of one frame, the second its own picture.
        picture(1, 2, (1, 0), 9),
        picture(2, 2, (2, 0), 9),
        picture(2, 3, FRAME, 9),
    ];
    let mut packets: Vec<(Option<u64>, &[u8])> = coded.iter().map(|c| (None, &c[..])).collect();
    packets[0].0 = Some(10_000);
    let data = stream(&packets);
    assert_eq!(
        times(&data),
        [
            (Some(10_000), true),
            (Some(15_400), false),
            (Some(19_000), true),
            (Some(22_600), false)
        ]
    );
    assert_eq!(
        pictures(&data)[2].data,
        [&coded[2][..], &coded[3][..]].concat()
    );
}

#[test]
fn stops_when_told_and_refuses_a_frame_past_the_limits() {
    let first = [&SEQUENCE_25[..], &picture(1, 0, FRAME, 100)].concat();
    let next = picture(1, 1, FRAME, 100);
    let data = stream(&[(Some(0), &first), (None, &next), (None, &next)]);
    let ps = super::super::read(&data[..], &Limits::default()).unwrap();
    let mut seen = 0;
    each_picture(&data[..], &ps, 0x1E0, &Limits::default(), |_| {
        seen += 1;
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, 1);
    let limits = Limits {
        max_allocation: 120,
        ..Limits::default()
    };
    assert!(
        each_picture(&data[..], &ps, 0x1E0, &limits, |_| Ok(
            ControlFlow::Continue(())
        ))
        .is_err()
    );
}

/// Two minutes of a keyframe a second and P-pictures, a packet each, with a sequence header
/// before every keyframe or the first alone.
fn long(repeated: bool) -> Vec<u8> {
    let coded: Vec<_> = (0..3000u16)
        .map(|n| {
            let own = picture(if n % 25 == 0 { 1 } else { 2 }, n % 25, FRAME, 200);
            if n == 0 || repeated && n % 25 == 0 {
                [&SEQUENCE_25[..], &own].concat()
            } else {
                own
            }
        })
        .collect();
    let packets: Vec<(Option<u64>, &[u8])> = (0..)
        .zip(&coded)
        .map(|(n, c)| (Some(90_000 + n * 3600), &c[..]))
        .collect();
    stream(&packets)
}

#[test]
fn starts_near_a_time_at_a_keyframe_it_can_decode() {
    let limits = Limits::default();
    let from = |data: &[u8], from: i64| {
        let ps = super::super::read(data, &limits).unwrap();
        let mut out = Vec::new();
        each_picture_from(data, &ps, 0x1E0, from, &limits, |p| {
            out.push(p);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        out
    };
    let data = long(true);
    let all = pictures(&data);
    assert_eq!(all.len(), 3000);
    // A minute and a half in: from a few seconds before, and the same frames from there on.
    let near = from(&data, 91 * 90_000 + 7);
    assert!(near.len() < all.len() / 3, "{}", near.len());
    assert!(all.ends_with(&near));
    let first = near.iter().find(|p| p.keyframe).unwrap();
    assert!(first.pts.unwrap() <= 91 * 90_000);
    // Before the file's start, and past its end.
    assert_eq!(from(&data, -5), all);
    assert!(all.ends_with(&from(&data, i64::MAX)));
    // With one sequence header, decoding can start nowhere but at it.
    let data = long(false);
    assert_eq!(from(&data, 91 * 90_000), pictures(&data));
}

#[test]
fn headers_alone_say_the_same_of_every_frame() {
    let data = long(true);
    let ps = super::super::read(&data[..], &Limits::default()).unwrap();
    let mut out = Vec::new();
    each_picture_header(&data[..], &ps, 0x1E0, &Limits::default(), |p| {
        assert!(p.data.len() < 100);
        out.push((p.offset, p.pts, p.keyframe));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let whole: Vec<_> = pictures(&data)
        .iter()
        .map(|p| (p.offset, p.pts, p.keyframe))
        .collect();
    assert_eq!(out, whole);
}

#[test]
fn small_frames_in_one_packet_hold_no_more_room_than_they_take() {
    let one = picture(2, 0, FRAME, 1);
    let data = stream(&[(Some(0), &one.repeat(2000))]);
    let found = pictures(&data);
    assert_eq!(found.len(), 2000);
    assert!(found.iter().all(|p| p.data == one));
    // The last few share the buffer with little else.
    let room: usize = found.iter().map(|p| p.data.capacity()).sum();
    assert!(room < 4 * data.len(), "{room} for {}", data.len());
}

#[test]
fn packets_without_data_take_no_room() {
    let first = [&SEQUENCE_25[..], &picture(1, 0, FRAME, 100)].concat();
    let mut splitter = Splitter::default();
    let mut push = |data: &[u8], pts| {
        splitter.push(&crate::ps::Chunk {
            offset: 0,
            pts,
            dts: None,
            data,
            frame_at: None,
            restarts: false,
        });
        assert!(splitter.next(false).is_none());
        splitter.marks.len()
    };
    push(&first, Some(9000));
    // Empty, or of a byte each.
    let held = (0..1000).map(|_| push(&[], Some(5))).max();
    assert!(held < Some(8), "{held:?}");
    let held = (0..1000).map(|_| push(&[0x55], Some(5))).max();
    assert!(held < Some(8), "{held:?}");
    // The time of one without data is no picture's.
    let data = stream(&[(Some(9000), &first), (Some(1), &[]), (None, &first)]);
    assert_eq!(times(&data), [(Some(9000), true), (Some(12_600), true)]);
}

#[test]
fn frames_before_a_new_rate_keep_theirs() {
    // 30,000 / 1001 frames a second: 3,003 ticks each.
    let mut faster = SEQUENCE_25;
    faster[7] = 0x14;
    let mut coded = vec![[&SEQUENCE_25[..], &picture(1, 0, FRAME, 9)].concat()];
    coded.extend((1..25).map(|n| picture(2, n, FRAME, 9)));
    // The last frame at the old rate is held, with a B-picture shown before it.
    coded.push(picture(2, 26, FRAME, 9));
    coded.push(picture(3, 25, FRAME, 9));
    coded.push([&faster[..], &picture(1, 0, FRAME, 9)].concat());
    coded.push(picture(2, 1, FRAME, 9));
    let mut packets: Vec<(Option<u64>, &[u8])> = coded.iter().map(|c| (None, &c[..])).collect();
    packets[0].0 = Some(5400);
    let found: Vec<_> = times(&stream(&packets)).iter().map(|t| t.0).collect();
    assert_eq!(
        found[24..],
        [91_800, 99_000, 95_400, 102_600, 105_603].map(Some)
    );
}

#[test]
fn a_second_fields_time_is_a_field_after_its_frames() {
    let coded = [
        [&SEQUENCE_25[..], &picture(1, 0, (1, 0), 9)].concat(),
        picture(2, 0, (2, 0), 9),
        picture(2, 1, FRAME, 9),
    ];
    let packets = [
        (None, &coded[0][..]),
        (Some(32_400), &coded[1]),
        (None, &coded[2]),
    ];
    assert_eq!(
        times(&stream(&packets)),
        [(Some(30_600), true), (Some(34_200), false)]
    );
}

#[test]
fn a_time_with_a_second_field_is_the_next_frames_that_starts_in_its_packet() {
    // Frames of two fields, the packets cut before each second field: each time is that of the
    // first frame to start in its packet, as ffmpeg's muxer counts them.
    let fields = |n: u16| [picture(1, n, (1, 0), 9), picture(2, n, (2, 0), 9)];
    let [a, b, c] = [0, 1, 2].map(fields);
    let first = [&SEQUENCE_25[..], &a[0]].concat();
    let second = [&a[1][..], &b[0]].concat();
    let third = [&b[1][..], &c[0]].concat();
    for stated in [Some(9000), None] {
        let packets = [
            (stated, &first[..]),
            (Some(12_600), &second),
            (Some(16_200), &third),
            (None, &c[1]),
        ];
        let found: Vec<_> = times(&stream(&packets)).iter().map(|t| t.0).collect();
        let want = [stated.map(|t| t as i64), Some(12_600), Some(16_200)];
        assert_eq!(found, want);
    }
    // A field after the first field's time, it's the second field's own.
    let packets = [
        (Some(9000), &first[..]),
        (Some(10_800), &second),
        (None, &b[1]),
    ];
    let found: Vec<_> = times(&stream(&packets)).iter().map(|t| t.0).collect();
    assert_eq!(found, [Some(9000), Some(12_600)]);
}

/// Every frame's time and data that reading from [`keyframe_before`] `time` gives from that
/// keyframe on, and the place in the file it reads from.
fn later(data: &[u8], time: i64) -> Option<(Vec<Picture>, u64)> {
    let limits = Limits::default();
    let ps = super::super::read(data, &limits).unwrap();
    let (at, key) = keyframe_before(data, &ps, 0x1E0, time, &limits).unwrap()?;
    let mut out = Vec::new();
    each_picture_at(data, &ps, 0x1E0, at, &limits, |p| {
        if !out.is_empty() || p.pts == Some(key) {
            out.push(p);
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    Some((out, at))
}

#[test]
fn finds_the_last_keyframe_decoding_can_start_at() {
    let data = long(true);
    let all = pictures(&data);
    let shown = |n: usize| all[n].pts.unwrap();
    for n in [0, 24, 25, 1499, 1500, 2999] {
        let (found, at) = later(&data, shown(n)).unwrap();
        assert_eq!(found, all[n / 25 * 25..], "at frame {n}");
        // Not everything before it is read: some seconds of the two minutes.
        let skipped = all[n / 25 * 25].offset - at;
        assert!(skipped < data.len() as u64 / 12, "at frame {n}: {skipped}");
    }
    assert_eq!(later(&data, shown(25) - 1).unwrap().0, all);
    assert_eq!(later(&data, i64::MAX).unwrap().0, all[2975..]);
    assert_eq!(later(&data, shown(0) - 1), None);
    // A keyframe without a sequence header isn't one.
    let data = long(false);
    assert_eq!(later(&data, shown(2999)).unwrap(), (pictures(&data), 0));
}

#[test]
fn a_keyframe_midway_has_the_time_a_reading_from_the_start_gives_it() {
    // A picture a second in two packets, the keyframe every 20 s without a time: counted on from
    // the picture before it, or back from the one after it, it's two seconds apart.
    let coded = |n: u64| match n % 20 {
        0 => [&SEQUENCE_25[..], &picture(1, 0, FRAME, 70_000)].concat(),
        n => picture(2, n as u16, FRAME, 70_000),
    };
    let coded: Vec<_> = (0..60).map(coded).collect();
    let mut packets = Vec::new();
    for (n, data) in (1..).zip(&coded) {
        for (part, data) in (0..).zip(data.chunks(40_000)) {
            let stated = part == 0 && (n == 1 || n % 20 != 1);
            let time = n * 90_000;
            packets.push((time + part * 9000, stated.then_some(time + 45_000), data));
        }
    }
    let data = packs(&packets);
    let all = pictures(&data);
    assert_eq!(all[20].pts, all[19].pts.map(|t| t + 3600));
    for quarter in (80..240).step_by(9) {
        let time = quarter * 22_500;
        let key = all.iter().rposition(|p| p.keyframe && p.pts <= Some(time));
        let (found, _) = later(&data, time).unwrap();
        assert!(found == all[key.unwrap()..], "at {time}");
    }
}
