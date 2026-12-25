//! Build a transport from one generated black 32x32 AVC picture and stereo silence.
use super::{exchange, serve};
use pieria_ts::{Codec, Frame, StreamSetup, Writer};

fn clip() -> Vec<u8> {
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
                config: vec![0x11, 0x90],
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
                    data: &[33, 16, 4, 96, 140, 28],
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
fn movie() -> (Vec<u8>, usize) {
    let record = vec![
        1, 66, 192, 10, 255, 225, 0, 22, 103, 66, 192, 10, 218, 37, 176, 17, 0, 0, 3, 0, 1, 0, 0,
        3, 0, 50, 15, 18, 38, 160, 1, 0, 4, 104, 206, 15, 200,
    ];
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
    for group in 0..192 {
        let start = group * 57600;
        let mut ts = vec![];
        writer.start_chunk(&mut ts);
        for (i, &data) in pictures.iter().enumerate() {
            let pts = start + i as i64 * 3600;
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
        for i in 0..30 {
            let pts = start + i * 1920;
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
            if group == 96 && middle == 0 && packet[1] & 31 == 1 && packet[2] == 0 {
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
    let (mut file, at) = movie();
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
