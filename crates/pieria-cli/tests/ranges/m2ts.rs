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
