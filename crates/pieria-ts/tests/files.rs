//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_ts::{AccessPoint, TransportStream, random_access_points, read};

fn open(name: &str) -> (std::fs::File, TransportStream) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let ts = read(&file, &Limits::default()).unwrap();
    (file, ts)
}

#[test]
fn h264_and_aac_in_a_transport_stream() {
    let (file, ts) = open("h264-aac.ts");
    assert_eq!((ts.packet_size, ts.prefix), (188, 0));
    let streams = &ts.programs[0].streams;
    // ffprobe: stream id 0x100 h264, 0x101 aac with language fra
    assert_eq!((streams[0].pid, streams[0].stream_type), (0x100, 0x1B));
    assert_eq!((streams[1].pid, streams[1].stream_type), (0x101, 0x0F));
    assert_eq!(streams[1].language.as_deref(), Some("fra"));
    // ffprobe packets: video pts 127920 to 304170, audio 126000 to 306480. ffmpeg packs ten
    // AAC frames into the last audio PES packet: ffprobe lists the frames after 289200 with no
    // position of their own, split from that packet, so 289200 is the container's last time.
    assert_eq!(
        (streams[0].first_pts, streams[0].last_pts),
        (Some(127_920), Some(304_170))
    );
    assert_eq!(
        (streams[1].first_pts, streams[1].last_pts),
        (Some(126_000), Some(289_200))
    );

    // ffprobe key frames (pts, dts, size, pos): 127920,127920,1275,564 and 217920,…,13912;
    // with no reordering, ffmpeg writes the presentation time alone.
    let points = random_access_points(&file, &ts, 0x100, &Limits::default()).unwrap();
    assert_eq!(
        points,
        [
            AccessPoint {
                offset: 564,
                pts: Some(127_920),
                dts: None
            },
            AccessPoint {
                offset: 13_912,
                pts: Some(217_920),
                dts: None
            },
        ]
    );
}

#[test]
fn hevc_and_ac_3_in_192_byte_packets() {
    let (file, ts) = open("hevc-ac3.m2ts");
    assert_eq!((ts.packet_size, ts.prefix), (192, 4));
    let streams = &ts.programs[0].streams;
    // ffprobe: stream id 0x1011 hevc, 0x1100 ac3
    assert_eq!((streams[0].pid, streams[0].stream_type), (0x1011, 0x24));
    assert_eq!(streams[1].pid, 0x1100);
    // ffprobe packets: video pts 133500 to 309750 (shown out of stored order), audio 133020
    // to 311580, the last seven AC-3 frames split from one PES packet starting at 294300.
    assert_eq!(
        (streams[0].first_pts, streams[0].last_pts),
        (Some(133_500), Some(309_750))
    );
    assert_eq!(
        (streams[1].first_pts, streams[1].last_pts),
        (Some(133_020), Some(294_300))
    );
    assert_eq!(streams[0].duration(), Some(309_750 - 133_500));

    // ffprobe key frames: 133500,126000,2835,576 and 223500,204750,2801,19008
    let points = random_access_points(&file, &ts, 0x1011, &Limits::default()).unwrap();
    assert_eq!(
        points,
        [
            AccessPoint {
                offset: 576,
                pts: Some(133_500),
                dts: Some(126_000)
            },
            AccessPoint {
                offset: 19_008,
                pts: Some(223_500),
                dts: Some(204_750)
            },
        ]
    );
}

#[test]
fn a_file_cut_anywhere_reads_or_fails_without_panicking() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac.ts");
    let whole = std::fs::read(path).unwrap();
    for len in (0..whole.len()).step_by(7) {
        let result = read(&whole[..len], &Limits::default());
        // Three packets are needed to tell the framing.
        if len < 3 * 188 {
            assert!(result.is_err(), "cut at {len}");
        }
    }
}
