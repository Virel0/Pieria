use super::*;
use crate::testing::{packet, pat, pes_start, pmt, psi_payload};

/// A stream with one program (map on 0x1000): H.264 video on 0x100 in French and an
/// unregistered private stream on 0x101. Video starts a PES packet every 3600 ticks from
/// 126,000, random access on the first and fourth; the private stream has no times.
fn stream(packets: usize) -> Vec<Vec<u8>> {
    let lang = vec![10, 4, b'f', b'r', b'a', 0];
    let mut out = vec![
        packet(0, true, false, &psi_payload(&pat(&[(1, 0x1000)]))),
        packet(
            0x1000,
            true,
            false,
            &psi_payload(&pmt(
                1,
                0x100,
                &[(0x1B, 0x100, lang), (0x06, 0x101, vec![])],
            )),
        ),
        packet(0x101, true, false, &[0xFF; 10]),
    ];
    for i in 0..packets {
        let pts = 126_000 + 3600 * i as u64;
        out.push(packet(
            0x100,
            true,
            i % 3 == 0,
            &pes_start(pts, Some(pts - 3600)),
        ));
        out.push(packet(0x100, false, false, &[0; 184]));
    }
    out
}

#[test]
fn reads_the_tables_and_each_streams_first_and_last_times() {
    let file = stream(10).concat();
    let ts = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!((ts.packet_size, ts.prefix), (188, 0));
    let program = &ts.programs[0];
    assert_eq!(
        (program.number, program.map_pid, program.clock_pid),
        (1, 0x1000, 0x100)
    );
    let video = &program.streams[0];
    assert_eq!(
        (video.pid, video.stream_type, video.language.as_deref()),
        (0x100, 0x1B, Some("fra"))
    );
    assert_eq!(
        (video.first_pts, video.last_pts),
        (Some(126_000), Some(126_000 + 9 * 3600))
    );
    assert_eq!(video.duration(), Some(9 * 3600));
    assert_eq!(
        program.streams[1].first_pts, None,
        "a stream without times has none"
    );
}

#[test]
fn finds_random_access_points_in_ts_and_m2ts() {
    let packets = stream(10);
    let file = packets.concat();
    let ts = read(file.as_slice(), &Limits::default()).unwrap();
    let points = random_access_points(file.as_slice(), &ts, 0x100, &Limits::default()).unwrap();
    // Packets 3, 9, 15 and 21 (counting from 0) start the 1st, 4th, 7th and 10th PES packets.
    assert_eq!(
        points.iter().map(|p| p.offset).collect::<Vec<_>>(),
        [3 * 188, 9 * 188, 15 * 188, 21 * 188]
    );
    assert_eq!(
        (points[1].pts, points[1].dts),
        (Some(126_000 + 3 * 3600), Some(126_000 + 2 * 3600))
    );

    let m2ts: Vec<u8> = packets
        .iter()
        .flat_map(|p| [vec![0x40, 0, 0, 0], p.clone()].concat())
        .collect();
    let ts = read(m2ts.as_slice(), &Limits::default()).unwrap();
    assert_eq!((ts.packet_size, ts.prefix), (192, 4));
    let points = random_access_points(m2ts.as_slice(), &ts, 0x100, &Limits::default()).unwrap();
    assert_eq!(points[1].offset, 9 * 192, "offsets count the prefix");
}

#[test]
fn the_33_bit_clock_wraps_once_in_a_duration() {
    let s = Stream {
        pid: 1,
        stream_type: 0x1B,
        language: None,
        registration: None,
        descriptors: Vec::new(),
        first_pts: Some((1 << 33) - 900),
        last_pts: Some(100),
    };
    assert_eq!(s.duration(), Some(1000));
}

#[test]
fn refuses_scrambled_streams_and_what_isnt_a_transport_stream() {
    let mut packets = stream(2);
    packets[3][3] |= 0x80;
    let file = packets.concat();
    assert!(matches!(
        read(file.as_slice(), &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    assert!(matches!(
        read(b"RIFF\0\0\0\0WAVEfmt ".as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let tables_missing: Vec<u8> = (0..5)
        .flat_map(|_| packet(0x100, false, false, &[0; 184]))
        .collect();
    assert!(matches!(
        read(tables_missing.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn steps_over_a_damaged_packet() {
    let mut packets = stream(4);
    packets[5][0] = 0x00;
    let file = packets.concat();
    let ts = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(ts.programs[0].streams[0].first_pts, Some(126_000));
}

#[test]
fn the_last_time_is_the_latest_shown_not_the_last_stored() {
    // Out-of-order frames: the last packet stored is shown before the one before it.
    let mut packets = stream(3);
    packets.push(packet(
        0x100,
        true,
        false,
        &pes_start(200_000, Some(190_000)),
    ));
    packets.push(packet(
        0x100,
        true,
        false,
        &pes_start(195_000, Some(192_000)),
    ));
    let file = packets.concat();
    let ts = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(ts.programs[0].streams[0].last_pts, Some(200_000));
}

#[test]
fn finds_the_packets_again_where_bytes_were_added_or_lost() {
    let packets = stream(1500);
    let whole = packets.concat();
    let ts = read(whole.as_slice(), &Limits::default()).unwrap();
    let points = |file: &[u8]| {
        let found = random_access_points(file, &ts, 0x100, &Limits::default()).unwrap();
        found.into_iter().map(|p| p.pts).collect::<Vec<_>>()
    };
    let all = points(&whole);
    assert_eq!(all.len(), 500);
    // Past the first block read, and across the end of one.
    for at in [700 * 188, 512 * 188 - 90, 1024 * 188 - 1] {
        let (before, after) = whole.split_at(at);
        let file = [before, &[0xAA; 100], after].concat();
        let found = points(&file);
        assert!(found.len() >= 499, "added at {at}: {}", found.len());
        assert_eq!(found.last(), all.last());
        let file = [before, &after[100..]].concat();
        let found = points(&file);
        assert!(found.len() >= 499, "lost at {at}: {}", found.len());
        assert_eq!(found.last(), all.last());

        // Read from a packet that isn't at a multiple of a packet's length, or from within one.
        let file = [before, &[0xAA; 100], after].concat();
        let start = (at / 188 + 21).next_multiple_of(2) + 1;
        let start = start * 188 + 100;
        assert_eq!(file[start], 0x47);
        let time = |from: usize| {
            first_pts_between(file.as_slice(), &ts, 0x100, from as u64..u64::MAX).unwrap()
        };
        let here = time(start);
        assert!(here.is_some());
        assert_eq!(time(start - 60), here, "within the packet before it");
        assert_ne!(time(start + 188), here, "past it");
    }
}

#[test]
fn bytes_that_never_come_back_into_step_end_the_walk() {
    let mut file = stream(600).concat();
    let ts = read(file.as_slice(), &Limits::default()).unwrap();
    let kept = file.len();
    file.extend(std::iter::repeat_n(0xAA, 300_000));
    let points = random_access_points(file.as_slice(), &ts, 0x100, &Limits::default()).unwrap();
    assert_eq!(points.len(), 200);
    assert!(points.iter().all(|p| p.offset < kept as u64));
}
