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
            pes(0xE0, 0x80, None, &[0]),
            pes(0xBD, 0x80, None, &[number, 1, 0, 1, 9, 9]),
        ]
        .concat();
        let expected = if listed {
            vec![0x1E0, u16::from(number)]
        } else {
            vec![0x1E0]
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
