//! Build a transport from one generated black 32x32 AVC picture and stereo silence.
use super::{exchange, serve};
use pieria_ts::{Codec, Frame, StreamSetup, Writer};

fn clip() -> Vec<u8> {
    with_audio(2, &[33, 16, 4, 96, 140, 28])
}

fn with_audio(channels: u8, silence: &[u8]) -> Vec<u8> {
    let record = vec![
        1, 100, 16, 10, 255, 225, 0, 20, 103, 100, 16, 10, 172, 185, 45, 128, 136, 0, 0, 3, 0, 8,
        0, 0, 3, 1, 144, 32, 1, 0, 5, 104, 238, 15, 44, 139,
    ];
    let mut writer = Writer::new(&[
        StreamSetup {
            pid: 256,
            codec: Codec::H264 { record },
            language: None,
        },
        StreamSetup {
            pid: 257,
            codec: Codec::Aac {
                config: vec![0x11, 0x80 | channels << 3],
            },
            language: None,
        },
    ])
    .unwrap();
    let mut ts = vec![];
    writer.start_chunk(&mut ts);
    for n in 0..16 {
        let pts = n * 3600;
        writer
            .write_frame(
                &Frame {
                    stream: 0,
                    pts,
                    dts: pts,
                    keyframe: true,
                    data: &[
                        0, 0, 0, 20, 101, 136, 132, 4, 191, 254, 247, 173, 223, 129, 77, 195, 43,
                        53, 107, 183, 221, 183, 79, 193,
                    ],
                },
                &mut ts,
            )
            .unwrap();
    }
    for n in 0..30 {
        let pts = n * 1920;
        writer
            .write_frame(
                &Frame {
                    stream: 1,
                    pts,
                    dts: pts,
                    keyframe: true,
                    data: silence,
                },
                &mut ts,
            )
            .unwrap();
    }
    writer.end_chunk(&mut ts);
    let mut file = vec![];
    for packet in ts.as_chunks::<188>().0 {
        file.extend_from_slice(&[1, 2, 3, 4]);
        file.extend_from_slice(packet);
    }
    file
}
const INDEX: &[&str] = &["keyframes-source", "0", "--m2ts-avc"];
fn segment(a: &str, b: &str, file: &[u8]) -> Result<Vec<u8>, i32> {
    exchange(&["segment-source", "0", "1", a, b, "--m2ts-avc"], file)
}

#[test]
fn m2ts_clock_and_independent_cuts() {
    let file = clip();
    let index: pieria_probe::KeyframeList = serde_json::from_slice(&serve(INDEX, &file)).unwrap();
    assert_eq!(index.start_ns, Some(0));
    assert_eq!(index.keyframes.len(), 16);
    assert_eq!(index.keyframes[8].pts_ns, 320000000);
    for (a, b, pts) in [("320000000", "end", 28800), ("first", "320000000", 0)] {
        let ts = segment(a, b, &file).unwrap();
        let info = pieria_ts::read(&ts, &Default::default()).unwrap();
        assert_eq!(info.packet_size, 188);
        let tracks = &info.programs[0].streams;
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].first_pts, Some(126000 + pts));
        assert_eq!(tracks[1].first_pts, Some(126000 + pts));
    }
    assert!(segment("first", "320000001", &file).is_err());
    assert!(segment("320000000", "320000000", &file).is_err());
    assert!(exchange(&["segment-source", "0", "1", "first", "end"], &file).is_err());
}

#[test]
fn m2ts_transport_or_clock_damage_refuses_both_jobs() {
    let file = clip();
    let at = file
        .as_chunks::<192>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| p[5] & 31 == 1 && p[6] == 0)
        .nth(4)
        .unwrap()
        .0
        * 192;
    let pes = at
        + file[at..at + 192]
            .windows(4)
            .position(|v| v == [0, 0, 1, 224])
            .unwrap();
    for (i, mask) in [
        (at + 5, 128),
        (at + 7, 1),
        (at + 7, 128),
        (pes + 9, 1),
        (pes + 13, 2),
    ] {
        let mut broken = file.clone();
        broken[i] ^= mask;
        assert!(exchange(INDEX, &broken).is_err());
        assert!(segment("first", "end", &broken).is_err());
    }
    assert!(exchange(INDEX, &file[..file.len() - 1]).is_err());
    assert!(exchange(INDEX, &vec![0; 12 * 1024 * 1024 + 192]).is_err());
}

// Sixteen encoded black pictures (IDR and fifteen predicted pictures)
// repeated with silence. Pad with null packets to require a distant seek.
fn movie(film: bool) -> (Vec<u8>, usize) {
    groups(film, 192)
}

fn groups(film: bool, count_groups: i64) -> (Vec<u8>, usize) {
    let record = if film {
        vec![
            1, 66, 192, 10, 255, 225, 0, 21, 103, 66, 192, 10, 218, 37, 176, 17, 0, 0, 3, 3, 233,
            0, 0, 187, 128, 15, 18, 38, 160, 1, 0, 4, 104, 206, 15, 200,
        ]
    } else {
        vec![
            1, 66, 192, 10, 255, 225, 0, 22, 103, 66, 192, 10, 218, 37, 176, 17, 0, 0, 3, 0, 1, 0,
            0, 3, 0, 50, 15, 18, 38, 160, 1, 0, 4, 104, 206, 15, 200,
        ]
    };
    let pictures: &[&[u8]] = &[
        &[
            0, 0, 0, 12, 101, 136, 132, 58, 38, 40, 0, 9, 2, 201, 215, 94,
        ],
        &[0, 0, 0, 5, 65, 154, 32, 38, 139],
        &[0, 0, 0, 5, 65, 154, 64, 42, 139],
        &[0, 0, 0, 5, 65, 154, 96, 42, 139],
        &[0, 0, 0, 5, 65, 154, 128, 42, 139],
        &[0, 0, 0, 5, 65, 154, 160, 42, 139],
        &[0, 0, 0, 5, 65, 154, 192, 42, 139],
        &[0, 0, 0, 5, 65, 154, 224, 42, 139],
        &[0, 0, 0, 5, 65, 155, 0, 42, 139],
        &[0, 0, 0, 5, 65, 155, 32, 42, 139],
        &[0, 0, 0, 5, 65, 155, 64, 42, 139],
        &[0, 0, 0, 5, 65, 155, 96, 42, 139],
        &[0, 0, 0, 5, 65, 155, 128, 42, 139],
        &[0, 0, 0, 5, 65, 155, 160, 42, 139],
        &[0, 0, 0, 5, 65, 155, 192, 42, 139],
        &[0, 0, 0, 5, 65, 155, 224, 42, 139],
    ];
    let mut writer = Writer::new(&[
        StreamSetup {
            pid: 256,
            codec: Codec::H264 { record },
            language: None,
        },
        StreamSetup {
            pid: 257,
            codec: Codec::Aac {
                config: vec![0x11, 0x90],
            },
            language: None,
        },
    ])
    .unwrap();
    let mut out = vec![];
    let mut middle = 0;
    let count = if film { 15 } else { 16 };
    let ticks = |i: i64| if film { (i * 15015 + 2) / 4 } else { i * 3600 };
    let mut sound = 0;
    for group in 0..count_groups {
        let start = group * count;
        let mut ts = vec![];
        writer.start_chunk(&mut ts);
        for (i, &data) in pictures.iter().take(count as usize).enumerate() {
            let pts = ticks(start + i as i64);
            writer
                .write_frame(
                    &Frame {
                        stream: 0,
                        pts,
                        dts: pts,
                        keyframe: i == 0,
                        data,
                    },
                    &mut ts,
                )
                .unwrap();
        }
        while sound < ticks(start + count) {
            let pts = sound;
            sound += 1920;
            writer
                .write_frame(
                    &Frame {
                        stream: 1,
                        pts,
                        dts: pts,
                        keyframe: true,
                        data: &[33, 16, 4, 96, 140, 28],
                    },
                    &mut ts,
                )
                .unwrap();
        }
        writer.end_chunk(&mut ts);
        for packet in ts.as_chunks::<188>().0 {
            if group == count_groups / 2 && middle == 0 && packet[1] & 31 == 1 && packet[2] == 0 {
                middle = out.len();
            }
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(packet);
        }
        for _ in 0..512 {
            out.extend_from_slice(&[0, 0, 0, 0, 71, 31, 255, 16]);
            out.extend_from_slice(&[255; 184]);
        }
    }
    (out, middle)
}

#[test]
fn distant_m2ts_requests_validate_their_own_idrs_and_transport() {
    let (mut file, at) = movie(false);
    let list = ["schedule-source", "0", "1", "--m2ts-window"];
    let read = |a: &str, b: &str, file: &[u8]| {
        exchange(&["segment-source", "0", "1", a, b, "--m2ts-window"], file)
    };
    let schedule: serde_json::Value = serde_json::from_slice(&serve(&list, &file)).unwrap();
    assert_eq!(schedule["starts_ns"].as_array().unwrap().len(), 192);
    assert_eq!(schedule["end_ns"], 122880000000_u64);
    assert!(exchange(INDEX, &file).is_err());
    for (a, b, pts) in [
        ("117760000000", "end", 10598400),
        ("61440000000", "66560000000", 5529600),
        ("first", "5120000000", 0),
    ] {
        let data = read(a, b, &file).unwrap();
        let info = pieria_ts::read(&data, &Default::default()).unwrap();
        let tracks = &info.programs[0].streams;
        assert_eq!(tracks[0].first_pts, Some(126000 + pts));
        assert_eq!(tracks[1].first_pts, Some(126000 + pts));
    }
    for (a, b) in [
        ("first", "end"),
        ("61440000000", "66560000001"),
        ("61480000000", "66560000000"),
        ("first", "32000000000"),
        ("-1", "end"),
        ("9223372036854775807", "end"),
    ] {
        assert!(read(a, b, &file).is_err());
    }
    assert!(at > 6 * 1024 * 1024 && file.len() - at > 2 * 1024 * 1024);
    let slice = at
        + file[at..at + 192]
            .windows(4)
            .position(|b| b == [0, 0, 1, 101])
            .unwrap()
        + 3;
    for (i, mask) in [(at + 7, 1), (at + 7, 128), (at + 5, 128), (slice, 4)] {
        file[i] ^= mask;
        // Scheduling never inspected this part of the movie. A corrupted
        // local packet or a predicted picture must fail without an answer.
        assert!(read("61440000000", "66560000000", &file).is_err());
        file[i] ^= mask;
    }
}

#[test]
fn fractional_movie_uses_absolute_frame_positions_for_distant_cuts() {
    let (mut file, at) = movie(true);
    let schedule: serde_json::Value = serde_json::from_slice(&serve(
        &["schedule-source", "0", "1", "--m2ts-window"],
        &file,
    ))
    .unwrap();
    // A 15-frame group does not land on the same quarter tick each time.
    let start = |group: i64| (group * 15 * 15015 + 2) / 4;
    let ns = |tick: i64| tick * 100000 / 9;
    for i in 0..192 {
        assert_eq!(schedule["starts_ns"][i], ns(start(i as i64)));
    }
    assert_eq!(schedule["end_ns"], ns(start(192)));
    let read = |a: i64, b: &str, file: &[u8]| {
        exchange(
            &[
                "segment-source",
                "0",
                "1",
                &ns(a).to_string(),
                b,
                "--m2ts-window",
            ],
            file,
        )
    };
    for (i, end) in [(185, "end".to_owned()), (95, ns(start(103)).to_string())] {
        let cut = read(start(i), &end, &file).unwrap();
        let info = pieria_ts::read(&cut, &Default::default()).unwrap();
        assert_eq!(
            info.programs[0].streams[0].first_pts,
            Some(126000 + start(i) as u64)
        );
        assert!(read(start(i) + 1, &end, &file).is_err());
    }
    let pes = at
        + file[at..at + 192]
            .windows(4)
            .position(|v| v == [0, 0, 1, 224])
            .unwrap();
    file[pes + 13] ^= 2;
    assert!(read(start(95), &ns(start(103)).to_string(), &file).is_err());
}

#[test]
fn preserve_fixed_aac_layouts_and_reject_changes() {
    for (channels, silence) in [
        (1, &[1, 24, 32, 7][..]),
        (2, &[33, 16, 4, 96, 140, 28][..]),
        (3, &[1, 24, 32, 1, 8, 128, 35, 4, 96, 224][..]),
        (4, &[1, 24, 32, 1, 8, 128, 35, 4, 96, 3, 24, 32, 7][..]),
        (
            5,
            &[1, 24, 32, 1, 8, 128, 35, 4, 96, 35, 16, 4, 96, 140, 28][..],
        ),
        (
            6,
            &[
                1, 24, 32, 1, 8, 128, 35, 4, 96, 35, 16, 4, 96, 140, 12, 35, 0, 0, 224,
            ][..],
        ),
    ] {
        let mut source = with_audio(channels, silence);
        let cut = segment("first", "end", &source).unwrap();
        let report = pieria_probe::probe(&cut, &Default::default()).unwrap();
        let pieria_probe::Details::Audio(audio) = &report.streams[1].details else {
            panic!()
        };
        assert_eq!(audio.channels, Some(u32::from(channels)));
        assert_eq!(audio.speakers, pieria_probe::speakers::from_aac(channels));
        let at = source.windows(2).rposition(|v| v == [0xff, 0xf1]).unwrap();
        source[at + 3] ^= 64;
        assert!(segment("first", "end", &source).is_err());
    }
}

#[test]
fn m2ts_seeks_across_a_long_gap_between_video_timestamps() {
    let (mut file, middle) = groups(false, 256);
    let last = [
        "segment-source",
        "0",
        "1",
        "158720000000",
        "end",
        "--m2ts-window",
    ];
    let expected = serve(&last, &file);
    // The first bisection probe now falls in the middle of a 1.125 MiB run
    // with no PES start. Treating the missing clock as a later timestamp
    // would move the search to the wrong half, beyond the 12 MiB cut budget.
    let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
    null.extend_from_slice(&[255; 184]);
    file.splice(middle..middle, null.repeat(6144));
    let (cut, requests) = super::counted_exchange(&last, &file).unwrap();
    assert_eq!(cut, expected);
    assert!(
        requests <= 32,
        "{requests} reads for one distant group range"
    );

    let first = [
        "segment-source",
        "0",
        "1",
        "first",
        "5120000000",
        "--m2ts-window",
    ];
    let (_, requests) = super::counted_exchange(&first, &file).unwrap();
    assert!(requests <= 6, "{requests} reads including the opening");
}

#[test]
fn m2ts_seeks_to_the_first_group_after_a_burst() {
    let (mut file, middle) = movie(false);
    let request = [
        "segment-source",
        "0",
        "1",
        "62080000000",
        "62720000000",
        "--m2ts-window",
    ];
    let expected = serve(&request, &file);
    // Separate the previous group's sixteen video packets by just
    // under 1 MiB each. The usual one-second lead would consume the
    // entire read window before reaching the requested IDR.
    let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
    null.extend_from_slice(&[255; 184]);
    let mut padded = Vec::new();
    for packet in file[middle..middle + 16 * 192].as_chunks::<192>().0 {
        padded.extend_from_slice(packet);
        padded.extend(null.repeat(5100));
    }
    file.splice(middle..middle + 16 * 192, padded);
    let (cut, reads) = super::counted_exchange(&request, &file).unwrap();
    assert_eq!(cut, expected);
    assert!(reads <= 100, "{reads} reads to cross a burst");
    // The hint is not enough. Require the requested IDR even when
    // a closer packet window was available.
    let at = middle + 16 * 5101 * 192;
    let slice = file[at..]
        .windows(4)
        .position(|b| b == [0, 0, 1, 101])
        .unwrap();
    file[at + slice + 3] ^= 4;
    assert!(exchange(&request, &file).is_err());
}

#[test]
fn m2ts_shares_the_window_between_a_dense_lead_and_the_requested_group() {
    dense_lead(2180, 0);
}

#[test]
fn m2ts_refines_the_seek_when_the_first_shorter_lead_is_still_too_long() {
    // Extra trailing packets move the first bisection point. The nearest
    // observed shorter lead now saves less than the opening probe size.
    dense_lead(2304, 4096);
    // Move it again. The first shorter lead now saves over 1.5 MiB
    // but still overflows until the remaining hints advance the start.
    dense_lead(2304, 13312);
}

#[test]
fn m2ts_refines_both_sides_of_the_short_lead_bracket() {
    // Each group takes more than 8 MiB. Both the requested group and
    // part of the preceding group must fit in a single packet window.
    dense_lead(2800, 0);
}

#[test]
fn m2ts_keeps_room_for_audio_after_a_dense_group() {
    // The requested group has four times the padding of its
    // predecessor. Its soundtrack nearly fills the remaining window.
    dense_groups(1000, 4000, 0);
}

fn dense_lead(padding: usize, tail: usize) {
    dense_groups(padding, padding, tail);
}

fn dense_groups(padding: usize, requested: usize, tail: usize) {
    let (mut file, middle) = movie(false);
    let request = [
        "segment-source",
        "0",
        "1",
        "62080000000",
        "62720000000",
        "--m2ts-window",
    ];
    let expected = serve(&request, &file);
    // The two groups fit separately but their combined packets exceed
    // one window. Neither needs an oversized picture or an extra read pass.
    let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
    null.extend_from_slice(&[255; 184]);
    let positions = file[middle..]
        .as_chunks::<192>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| p[5] & 31 == 1 && p[6] == 0)
        .take(32)
        .map(|(i, _)| middle + i * 192)
        .collect::<Vec<_>>();
    file.extend(null.repeat(tail));
    let start = positions[16] + 16 * padding * 192;
    for (n, at) in positions.into_iter().enumerate().rev() {
        let padding = if n < 16 { padding } else { requested };
        file.splice(at + 192..at + 192, null.repeat(padding));
    }
    let (cut, reads) = super::counted_exchange(&request, &file).unwrap();
    assert_eq!(cut, expected);
    assert!(reads < 100);
    // The closer clock does not excuse a gap in the audio transport.
    let audio = file[start..]
        .as_chunks::<192>()
        .0
        .iter()
        .position(|p| p[5] & 31 == 1 && p[6] == 1)
        .unwrap()
        * 192
        + start;
    file[audio + 7] ^= 1;
    assert!(exchange(&request, &file).is_err());
    file[audio + 7] ^= 1;
    let idr = file[start..start + 192]
        .windows(4)
        .position(|b| b == [0, 0, 1, 101])
        .unwrap();
    file[start + idr + 3] ^= 4;
    assert!(exchange(&request, &file).is_err());
}

/// Where the video pictures of `file` from byte `from` on start.
fn picture_packets(file: &[u8], from: usize) -> Vec<usize> {
    file[from..]
        .as_chunks::<192>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| p[5] & 31 == 1 && p[6] == 0)
        .map(|(i, _)| from + i * 192)
        .collect()
}

#[test]
fn m2ts_keeps_a_lead_that_reaches_the_tables_when_the_window_has_room() {
    for padding in [700, 1000, 1800] {
        let (mut file, middle) = movie(false);
        let request = [
            "segment-source",
            "0",
            "1",
            "62080000000",
            "62720000000",
            "--m2ts-window",
        ];
        let expected = serve(&request, &file);
        let pictures = picture_packets(&file, middle);
        // The program tables come 0.24 s before the requested picture,
        // not right in front of it.
        let (tables, early) = (pictures[16] - 2 * 192, pictures[10]);
        assert!(file[tables + 5] & 31 == 0 && file[tables + 6] == 0);
        file[early..pictures[16]].rotate_right(2 * 192);
        // Both groups and the lead still fit well within one window.
        let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
        null.extend_from_slice(&[255; 184]);
        for at in picture_packets(&file, middle).into_iter().take(32).rev() {
            file.splice(at + 192..at + 192, null.repeat(padding));
        }
        assert!(
            exchange(&request, &file).is_ok_and(|cut| cut == expected),
            "{padding} packets a picture"
        );
    }
}

#[test]
fn m2ts_keeps_the_lead_it_found_when_a_later_probe_says_nothing() {
    let (mut file, middle) = movie(false);
    let request = [
        "segment-source",
        "0",
        "1",
        "62080000000",
        "62720000000",
        "--m2ts-window",
    ];
    let expected = serve(&request, &file);
    let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
    null.extend_from_slice(&[255; 184]);
    let pictures = picture_packets(&file, middle);
    // The next group is too dense for the window to reach half a second
    // past the cut, but its first picture arrives whole.
    for &at in pictures[34..44].iter().rev() {
        file.splice(at..at, null.repeat(5000));
    }
    // More than a probe's length holds no picture just before the cut.
    // The search has a usable lead by the time a probe falls in there.
    file.splice(pictures[16]..pictures[16], null.repeat(12000));
    for &at in pictures[..16].iter().rev() {
        file.splice(at + 192..at + 192, null.repeat(200));
    }
    assert!(exchange(&request, &file).is_ok_and(|cut| cut == expected));
}

#[test]
fn m2ts_keeps_the_longer_lead_when_the_search_runs_out_of_bytes() {
    // The tables come 0.28 s before the requested picture and each picture
    // of the group before takes most of a MiB, so the search spends all
    // its bytes: before it settles, or while it checks what it settled on.
    for (padding, tail) in [(5100, 13312), (3500, 30000)] {
        let (mut file, middle) = movie(false);
        let request = [
            "segment-source",
            "0",
            "1",
            "62080000000",
            "62720000000",
            "--m2ts-window",
        ];
        let expected = serve(&request, &file);
        let mut null = vec![0, 0, 0, 0, 71, 31, 255, 16];
        null.extend_from_slice(&[255; 184]);
        file.extend(null.repeat(tail));
        let pictures = picture_packets(&file, middle);
        file[pictures[9]..pictures[16]].rotate_right(2 * 192);
        for &at in picture_packets(&file, middle)[..16].iter().rev() {
            file.splice(at + 192..at + 192, null.repeat(padding));
        }
        assert!(
            exchange(&request, &file).is_ok_and(|cut| cut == expected),
            "{padding} packets a picture"
        );
    }
}

#[test]
fn m2ts_uses_the_remaining_partial_batch_to_find_the_boundary() {
    // The seek has less than five steps left. Its final decode clock
    // lets the entire group and the audio fit in the packet window.
    dense_groups(2000, 3500, 0);
}
