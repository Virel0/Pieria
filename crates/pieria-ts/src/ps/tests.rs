use super::*;
use crate::testing::time_field;

/// A pack header with clock reference `scr` and `stuffing` stuffing bytes, field by field as
/// H.222.0 lays it out: 01, then 3, 15 and 15 bits of clock with marker bits after each.
fn pack(scr: u64, stuffing: u8) -> Vec<u8> {
    let bits = 1u64 << 46
        | (scr >> 30 & 7) << 43
        | 1 << 42
        | (scr >> 15 & 0x7FFF) << 27
        | 1 << 26
        | (scr & 0x7FFF) << 11
        | 1 << 10
        | 1;
    let mut out = vec![0, 0, 1, 0xBA];
    out.extend_from_slice(&bits.to_be_bytes()[2..]);
    out.extend_from_slice(&[0x01, 0x89, 0xC3, 0xF8 | stuffing]);
    out.extend(std::iter::repeat_n(0xFF, stuffing.into()));
    out
}

/// A PES packet of stream `code` with `flags` in its first header byte.
fn pes(code: u8, flags: u8, pts: Option<u64>, data: &[u8]) -> Vec<u8> {
    let mut header = vec![flags];
    match pts {
        Some(pts) => {
            header.extend_from_slice(&[0x80, 5]);
            header.extend_from_slice(&time_field(0b0010, pts));
        }
        None => header.extend_from_slice(&[0, 0]),
    }
    let length = (header.len() + data.len()) as u16;
    let mut out = vec![0, 0, 1, code];
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    out
}

fn open(data: &[u8]) -> Result<ProgramStream, Error> {
    read(data, &Limits::default())
}

fn ids(data: &[u8]) -> Vec<u16> {
    open(data).unwrap().streams.iter().map(|s| s.id).collect()
}

#[test]
fn reads_packs_with_stuffing_and_packets_of_any_length() {
    let long = vec![7; 60_000];
    let data = [
        pack(100, 7),
        pes(0xE0, 0x80, Some(5000), &long),
        pes(0xC1, 0x80, Some(4000), &[1, 2, 3]),
        pack(200, 0),
        pes(0xE0, 0x80, None, &long),
        vec![0, 0, 1, 0xB9],
    ]
    .concat();
    let ps = open(&data).unwrap();
    let found: Vec<_> = ps
        .streams
        .iter()
        .map(|s| (s.id, s.first_pts, s.first.len(), s.last_len))
        .collect();
    assert_eq!(
        found,
        [(0x1E0, Some(5000), 2, 60_000), (0x1C1, Some(4000), 1, 3)]
    );
}

#[test]
fn numbers_private_stream_1_as_ffprobe_was_seen_to() {
    // Each number and whether ffprobe listed a stream for it.
    for (number, listed) in [
        (0x00, false),
        (0x1F, false),
        (0x20, true),
        (0x3F, true),
        (0x40, false),
        (0x49, true),
        (0x69, true),
        (0x7F, false),
        (0x80, true),
        (0x87, true),
        (0x8F, true),
        (0x90, false),
        (0x97, false),
        (0x98, true),
        (0xA0, true),
        (0xCF, true),
        (0xD0, false),
        (0xFF, false),
    ] {
        let data = [
            pack(0, 0),
            pes(0xBD, 0x80, None, &[number, 1, 0, 1, 9, 9]),
            pes(0xE0, 0x80, None, &[0]),
        ]
        .concat();
        let expected = if listed {
            [u16::from(number), 0x1E0]
        } else {
            // After those it does, whose places it leaves as they are.
            [0x1E0, u16::from(number)]
        };
        assert_eq!(ids(&data), expected, "{number:02x}");
    }
}

#[test]
fn starts_an_audio_stream_at_the_frame_its_header_points_to() {
    let first = |pointer: [u8; 2]| {
        let sub = [&[0x80, 1][..], &pointer, &[1, 2, 3, 4, 5]].concat();
        let data = [pack(0, 0), pes(0xBD, 0x80, None, &sub)].concat();
        open(&data).unwrap().streams[0].first[0].data.clone()
    };
    assert_eq!(first([0, 1]), [1, 2, 3, 4, 5]);
    assert_eq!(first([0, 4]), [4, 5]);
    // No frame starts in the packet, or it says one does past its end.
    assert_eq!(first([0, 0]), [1, 2, 3, 4, 5]);
    assert_eq!(first([9, 9]), [1, 2, 3, 4, 5]);
}

#[test]
fn goes_on_from_the_next_pack_after_damage() {
    let video = |n: u8| [pack(n.into(), 0), pes(0xE0, 0x80, None, &[n; 40])].concat();
    let mut data = [video(1), video(2), video(3)].concat();
    // The second packet's length says more than it holds: the walk lands within the third pack.
    let second = video(1).len() + 14;
    data[second + 5] += 10;
    let ps = open(&data).unwrap();
    let mut seen = Vec::new();
    each_chunk(&data[..], &ps, 0x1E0, |c| {
        seen.push(c.data[0]);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(seen, [1, 2]);
    // Bytes that belong to nothing between two packs lose no packet.
    let data = [video(1), vec![0xAA; 300_000], video(2)].concat();
    let ps = open(&data).unwrap();
    assert_eq!(ps.streams[0].first.len(), 2);
}

#[test]
fn refuses_scrambled_packets() {
    let clear = [pack(0, 0), pes(0xE0, 0x80, None, &[1])].concat();
    let scrambled = [
        &clear[..],
        &pack(1, 0),
        &pes(0xBD, 0x90, None, &[0x80, 0, 0, 0]),
    ]
    .concat();
    assert!(open(&clear).is_ok());
    assert!(matches!(open(&scrambled), Err(Error::Unsupported { .. })));
}

#[test]
fn passes_over_packets_with_mpeg_1s_header() {
    let data = [
        pack(0, 0),
        pes(0xE0, 0x80, None, &[1]),
        pes(0xC0, 0x31, None, &[1]),
    ]
    .concat();
    assert_eq!(ids(&data), [0x1E0]);
}

#[test]
fn refuses_files_without_packs_or_streams() {
    assert!(matches!(open(b"RIFF1234"), Err(Error::Invalid { .. })));
    assert!(matches!(open(&pack(0, 0)), Err(Error::Invalid { .. })));
    assert!(matches!(open(&[0, 0, 1]), Err(Error::Truncated { .. })));
}

#[test]
fn a_clock_that_slips_a_little_does_not_start_again() {
    let at = |scr: u64, pts: u64| [pack(scr, 0), pes(0xE0, 0x80, Some(pts), &[0])].concat();
    let slipped = [at(90_000, 100_000), at(50_000, 60_000)].concat();
    assert_eq!(open(&slipped).unwrap().streams[0].last_pts, Some(100_000));
    let again = [at(90_000, 100_000), at(40_000, 60_000)].concat();
    let ps = open(&again).unwrap();
    // One packet alone has no step to end by, so the second starts at its time.
    assert_eq!(ps.time(1000, 60_000), 100_000);
    assert_eq!(ps.time(0, 60_000), 60_000);
}

/// AC-3's sync word and header for 48,000 Hz, 32 kbit/s and stereo: a frame of 128 bytes.
fn ac3_frame() -> Vec<u8> {
    let mut frame = vec![0x0B, 0x77, 0, 0, 0x00, 0x40, 0x40];
    frame.resize(128, 0x20);
    frame
}

#[test]
fn reads_ac3_that_dvds_header_does_not_precede() {
    let frame = ac3_frame();
    let two = [&frame[..], &frame].concat();
    // Its packets cut anywhere: the second starts within a frame, with a subpicture's number.
    let (a, b) = two.split_at(150);
    let data = [
        pack(0, 0),
        pes(0xE0, 0x80, None, &[0]),
        pes(0xBD, 0x80, Some(9000), a),
        pes(0xBD, 0x80, Some(9500), b),
    ]
    .concat();
    assert_eq!(b[0], 0x20);
    let ps = open(&data).unwrap();
    assert_eq!(ids(&data), [0x1E0, 0x80]);
    assert_eq!(ps.streams[1].first_pts, Some(9000));
    let mut seen = Vec::new();
    each_chunk(&data[..], &ps, 0x80, |c| {
        seen.extend_from_slice(c.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(seen, two);
    // The file starts within a frame: what comes before the first whole one is of it too.
    let cut = [
        pack(0, 0),
        pes(0xBD, 0x80, None, b),
        pes(0xBD, 0x80, None, a),
    ]
    .concat();
    assert_eq!(ids(&cut), [0x80]);
    // The sync word alone, with no frame's header after it, is a number DVD doesn't use.
    let not = [
        pack(0, 0),
        pes(0xBD, 0x80, None, &[0x0B, 0x77, 0, 0, 0xFF, 0xFF, 0xFF]),
    ]
    .concat();
    assert_eq!(ids(&not), [0x0B]);
}

/// A minute and more of video, a packet and a pack each 40 ms, with the clock reference `scr`
/// gives for the pack at a time.
fn minutes(packets: u64, scr: impl Fn(u64) -> u64) -> Vec<u8> {
    (0..packets)
        .flat_map(|n| {
            let t = 90_000 + n * 3600;
            [
                pack(scr(n).min(WRAPS - 1), 0),
                pes(0xE0, 0x80, Some(t + 27_000), &[0; 20]),
                pes(0xC0, 0x80, Some(t + 9_000), &[0; 20]),
            ]
            .concat()
        })
        .collect()
}

const WRAPS: u64 = 1 << 33;

#[test]
fn a_damaged_clock_reference_moves_nothing() {
    let right = |n: u64| 90_000 + n * 3600;
    let last = |data: &[u8]| {
        let ps = open(data).unwrap();
        ps.streams.iter().map(|s| s.last_pts).collect::<Vec<_>>()
    };
    let whole = last(&minutes(3000, right));
    assert_eq!(whole[0], Some(117_000 + 2999 * 3600));
    type Damage = fn(u64) -> Option<u64>;
    let damages: [Damage; 7] = [
        |n| (n == 1000).then_some(0),
        // One that jumps ahead, which the next goes back from.
        |n| (n == 1000).then_some(400_000_000),
        |n| (n % 300 == 7).then_some(n),
        // Several in a row.
        |n| (1000..1010).contains(&n).then_some(5),
        |n| (n == 2999).then_some(0),
        |n| (n == 0).then_some(400_000_000),
        // Damage to the first, and to others later.
        |n| (n == 0 || n % 700 == 9).then_some(400_000_000),
    ];
    for (i, damage) in damages.iter().enumerate() {
        let data = minutes(3000, |n| damage(n).unwrap_or(right(n)));
        assert_eq!(last(&data), whole, "{i}");
    }
    // A damaged pack before any time leaves a join after it to be seen.
    let one = minutes(100, right);
    let two = [&pack(400_000_000, 0)[..], &one, &one].concat();
    assert_eq!(last(&two)[0], Some(117_000 + 199 * 3600 + 18_000));
}

#[test]
fn a_damaged_clock_reference_moves_nothing_where_few_packs_are_looked_at() {
    // 20 MB, most of it past what's read pack by pack.
    let padding = pes(0xBE, 0xFF, None, &[0xFF; 6500]);
    let file = |damaged: bool, from: u64, packets: u64| -> Vec<u8> {
        (from..from + packets)
            .flat_map(|n| {
                let t = 90_000 + n * 3600;
                // Every fifth pack from 100 on, so that some looks land on one.
                let scr = if damaged && n % 5 == 0 && n > 100 {
                    0
                } else {
                    t
                };
                [
                    pack(scr, 0),
                    pes(0xE0, 0x80, Some(t + 27_000), &[0; 20]),
                    padding.clone(),
                ]
                .concat()
            })
            .collect()
    };
    let last = |data: &[u8]| open(data).unwrap().streams[0].last_pts;
    assert_eq!(last(&file(false, 0, 3000)), Some(117_000 + 2999 * 3600));
    assert_eq!(last(&file(true, 0, 3000)), Some(117_000 + 2999 * 3600));
    // Joined there, the times still go on from one part to the next.
    let two = [file(true, 0, 2000), file(true, 0, 1000)].concat();
    assert_eq!(last(&two), Some(117_000 + 2999 * 3600));
}

#[test]
fn a_file_can_last_longer_than_half_the_clock() {
    // A pack every ten minutes, for 14 hours, and for three days.
    for hours in [14, 72] {
        let data: Vec<u8> = (0..=hours * 6)
            .flat_map(|n: u64| {
                let t = n * 600 * 90_000 + 45_000;
                [
                    pack(t % WRAPS, 0),
                    pes(0xE0, 0x80, Some((t + 9000) % WRAPS), &[0]),
                ]
                .concat()
            })
            .collect();
        let s = &open(&data).unwrap().streams[0];
        let length = s.last_pts.unwrap() - s.first_pts.unwrap();
        assert_eq!(length, hours as i64 * 3600 * 90_000);
    }
}
