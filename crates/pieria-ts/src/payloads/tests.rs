use super::*;
use crate::{Program, Stream};

/// A transport packet of `pid` carrying `payload` (up to 184 bytes), padded to 188 bytes with
/// an adaptation field of stuffing in front of it when the payload is shorter.
fn packet(pid: u16, unit_start: bool, scrambled: bool, payload: &[u8]) -> Vec<u8> {
    let full = payload.len() == 184;
    let mut p = vec![
        0x47,
        (u8::from(unit_start) << 6) | u8::try_from(pid >> 8).unwrap(),
        u8::try_from(pid & 0xFF).unwrap(),
        if scrambled { 0x80 } else { 0 } | if full { 0x10 } else { 0x30 },
    ];
    if !full {
        let field = 183 - payload.len();
        p.push(u8::try_from(field).unwrap());
        if field > 0 {
            p.push(0);
            p.extend(std::iter::repeat_n(0xFF, field - 1));
        }
    }
    p.extend_from_slice(payload);
    assert_eq!(p.len(), 188);
    p
}

/// The start of a PES packet of `stream_id` declaring `length`, with a PTS of 90000.
fn pes_start(stream_id: u8, length: u16) -> Vec<u8> {
    let l = length.to_be_bytes();
    vec![
        0, 0, 1, stream_id, l[0], l[1], 0x80, 0x80, 5, 0x21, 0, 0x05, 0xBF, 0x21,
    ]
}

fn stream(pid: u16) -> Stream {
    Stream {
        pid,
        stream_type: 0x1B,
        language: None,
        registration: None,
        descriptors: Vec::new(),
        first_pts: None,
        last_pts: None,
    }
}

fn ts(pids: &[u16]) -> TransportStream {
    TransportStream {
        packet_size: 188,
        prefix: 0,
        programs: vec![Program {
            number: 1,
            map_pid: 0x1000,
            clock_pid: pids[0],
            streams: pids.iter().map(|&p| stream(p)).collect(),
        }],
    }
}

#[test]
fn puts_packets_together_and_ends_them_by_length_or_the_next_start() {
    let mut file = Vec::new();
    // Audio: declared length 8 (3 header bytes, 5 timestamp bytes) plus 300 bytes of data,
    // across three packets.
    let mut start = pes_start(0xC0, 8 + 300);
    start.extend(std::iter::repeat_n(0xAA, 100));
    file.extend(packet(0x101, true, false, &start));
    file.extend(packet(0x101, false, false, &[0xAA; 184]));
    file.extend(packet(0x101, false, false, &[0xAA; 16]));
    // Video: unbounded, ended by the next start; a scrambled packet between is left out.
    let mut video = pes_start(0xE0, 0);
    video.extend_from_slice(&[0, 0, 0, 1, 0x09, 0xF0]);
    file.extend(packet(0x100, true, false, &video));
    file.extend(packet(0x100, false, true, &[0xEE; 50]));
    file.extend(packet(0x100, false, false, &[0x65; 20]));
    file.extend(packet(0x100, true, false, &pes_start(0xE0, 0)));
    file.extend(packet(0x101, true, false, &pes_start(0xC0, 8)));

    let got = first_payloads(&file, &ts(&[0x100, 0x101]), 1, &Limits::default()).unwrap();
    assert_eq!(got.len(), 2);
    let audio = &got[0];
    assert_eq!(
        (audio.pid, audio.offset, audio.pts),
        (0x101, 0, Some(90_000))
    );
    assert_eq!(audio.data, vec![0xAA; 300]);
    let video = &got[1];
    assert_eq!((video.pid, video.offset), (0x100, 3 * 188));
    assert_eq!(video.data.len(), 6 + 20);
    assert_eq!(&video.data[..6], &[0, 0, 0, 1, 0x09, 0xF0]);
}

#[test]
fn keeps_as_many_per_stream_as_asked() {
    let mut file = Vec::new();
    for i in 0..4u8 {
        let mut start = pes_start(0xC0, 9);
        start.push(i);
        file.extend(packet(0x101, true, false, &start));
    }
    let got = first_payloads(&file, &ts(&[0x101]), 3, &Limits::default()).unwrap();
    let firsts: Vec<_> = got.iter().map(|p| p.data.clone()).collect();
    assert_eq!(firsts, [vec![0], vec![1], vec![2]]);
}

#[test]
fn reads_real_h264_and_aac_payloads() {
    let file = std::fs::File::open(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac.ts"),
    )
    .unwrap();
    let ts = crate::read(&file, &Limits::default()).unwrap();
    let got = first_payloads(&file, &ts, 2, &Limits::default()).unwrap();
    let streams = &ts.programs[0].streams;
    let video = got.iter().find(|p| p.pid == streams[0].pid).unwrap();
    let audio = got.iter().find(|p| p.pid == streams[1].pid).unwrap();
    // H.264 in Annex B form starts with a start code; AAC in ADTS with its sync word.
    assert!(video.data.starts_with(&[0, 0, 0, 1]) || video.data.starts_with(&[0, 0, 1]));
    assert_eq!(audio.data[0..2], [0xFF, 0xF1]);
    assert_eq!(video.pts, streams[0].first_pts);
    assert_eq!(got.iter().filter(|p| p.pid == audio.pid).count(), 2);
}

#[test]
fn hands_every_packet_of_one_stream_and_the_last_at_the_end() {
    let mut file = Vec::new();
    // Bounded, across two transport packets, then one cut short by the next start.
    let mut start = pes_start(0xBD, 8 + 200);
    start.extend(std::iter::repeat_n(1, 100));
    file.extend(packet(0x101, true, false, &start));
    file.extend(packet(0x100, true, false, &pes_start(0xE0, 0)));
    file.extend(packet(0x101, false, false, &[1; 100]));
    let mut cut = pes_start(0xBD, 8 + 500);
    cut.extend([2; 10]);
    file.extend(packet(0x101, true, false, &cut));
    // Scrambled data is left out; an unbounded packet ends with the file.
    file.extend(packet(
        0x101,
        true,
        false,
        &[pes_start(0xBD, 0), vec![3; 4]].concat(),
    ));
    file.extend(packet(0x101, false, true, &[9; 30]));
    file.extend(packet(0x101, false, false, &[3; 6]));
    let mut got = Vec::new();
    each_payload(
        &file,
        &ts(&[0x100, 0x101]),
        0x101,
        &Limits::default(),
        |p| {
            got.push((p.offset, p.data.clone()));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(
        got,
        [
            (0, vec![1; 200]),
            (3 * 188, vec![2; 10]),
            (4 * 188, vec![3; 10])
        ]
    );
}

#[test]
fn stops_when_asked() {
    let mut file = Vec::new();
    for i in 0..4u8 {
        file.extend(packet(
            0x101,
            true,
            false,
            &[pes_start(0xC0, 9), vec![i]].concat(),
        ));
    }
    let mut got = Vec::new();
    each_payload(&file, &ts(&[0x101]), 0x101, &Limits::default(), |p| {
        got.push(p.data.clone());
        Ok(if got.len() == 2 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })
    .unwrap();
    assert_eq!(got, [vec![0], vec![1]]);
}

#[test]
fn reads_the_packets_that_start_within_a_stretch() {
    let mut file = Vec::new();
    for i in 0..5u8 {
        file.extend(packet(
            0x101,
            true,
            false,
            &[pes_start(0xC0, 0), vec![i; 4]].concat(),
        ));
        file.extend(packet(0x101, false, false, &[i; 20]));
    }
    let mut got = Vec::new();
    // From the middle of the second PES packet (its continuation) to the start of the fifth:
    // the third and fourth, the fourth completed from the packet after it.
    let bytes = 3 * 188 + 10..8 * 188;
    each_payload_between(
        &file,
        &ts(&[0x101]),
        0x101,
        bytes,
        &Limits::default(),
        |p, _| {
            got.push((p.offset, p.data.first().copied()));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(got, [(4 * 188, Some(2)), (6 * 188, Some(3))]);
    // The first time after a point is the first PES packet start's.
    let ts = ts(&[0x101]);
    let found = crate::first_pts_between(&file, &ts, 0x101, 5 * 188..u64::MAX).unwrap();
    let (pts, _) = crate::pes::timestamps(&pes_start(0xC0, 0));
    assert_eq!(found, pts);
    assert!(pts.is_some());
    assert_eq!(
        crate::first_pts_between(&file, &ts, 0x102, 0..u64::MAX).unwrap(),
        None
    );
    assert_eq!(
        crate::first_pts_between(&file, &ts, 0x101, 9 * 188..u64::MAX).unwrap(),
        None
    );
}

#[test]
fn tells_which_packets_are_marked_as_random_access_points() {
    let mut file = Vec::new();
    for i in 0..4u8 {
        let mut start = packet(
            0x101,
            true,
            false,
            &[pes_start(0xE0, 0), vec![i; 4]].concat(),
        );
        if i % 2 == 0 {
            // The adaptation field's flags: random access.
            start[5] |= 0x40;
        }
        file.extend(start);
        file.extend(packet(0x101, false, false, &[i; 20]));
    }
    let mut got = Vec::new();
    each_payload_between(
        &file,
        &ts(&[0x101]),
        0x101,
        0..u64::MAX,
        &Limits::default(),
        |p, marked| {
            got.push((p.offset, marked));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(
        got,
        [
            (0, true),
            (2 * 188, false),
            (4 * 188, true),
            (6 * 188, false)
        ]
    );
}

#[test]
fn reads_several_streams_at_once_and_says_where_packets_are_missing() {
    let counted = |pid: u16, start: bool, counter: u8, payload: &[u8]| {
        let mut p = packet(pid, start, false, payload);
        p[3] |= counter;
        p
    };
    let first = |fill: u8| [&pes_start(0xE0, 0)[..], &[fill; 170]].concat();
    let data = [
        counted(256, true, 0, &first(1)),
        counted(257, true, 5, &first(2)),
        counted(256, false, 1, &[1; 184]),
        // One of the first stream's is missing before its next PES packet, one of the other's
        // within it.
        counted(256, true, 3, &first(3)),
        counted(257, false, 7, &[2; 184]),
        counted(257, true, 8, &first(4)),
        counted(256, false, 4, &[3; 184]),
    ]
    .concat();
    let mut got = Vec::new();
    let of = |pids: &[u16], stop: usize, got: &mut Vec<(u16, u8, usize, bool)>| {
        let all = 0..data.len() as u64;
        let limits = Limits::default();
        each_payload_of(
            data.as_slice(),
            &ts(&[256, 257]),
            pids,
            all,
            &limits,
            |p, how| {
                got.push((p.pid, p.data[0], p.data.len(), how.broken));
                Ok(if got.len() == stop {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )
        .unwrap();
    };
    of(&[256, 257], 0, &mut got);
    let all = [
        (256, 1, 354, true),
        (257, 2, 354, true),
        (256, 3, 354, false),
        (257, 4, 170, false),
    ];
    assert_eq!(got, all);
    got.clear();
    of(&[256, 257], 3, &mut got);
    assert_eq!(got, all[..3]);
}

#[test]
fn what_was_lost_before_a_whole_packet_doesnt_mark_it() {
    // PES packets that say how long they are, each complete before the next starts, then the
    // counter jumps, as where recordings are joined.
    let whole = |counter: u8, fill: u8| {
        let data = [&pes_start(0xE0, 8 + 20)[..], &[fill; 20]].concat();
        let mut p = packet(256, true, false, &data);
        p[3] |= counter;
        p
    };
    let data = [whole(0, 1), whole(1, 2), whole(9, 3), whole(10, 4)].concat();
    let mut got = Vec::new();
    let all = 0..u64::MAX;
    let limits = Limits::default();
    each_payload_of(&data, &ts(&[256]), &[256], all, &limits, |p, how| {
        got.push((p.data[0], p.data.len(), how.broken));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(got, [1, 2, 3, 4].map(|n| (n, 20, false)));
}
