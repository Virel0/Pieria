use pieria_core::Limits;

use super::*;
use crate::packet::PACKET;
use crate::{Payload, first_payloads, random_access_points, read};

/// An H.264 record with 4-byte lengths, one SPS and one PPS.
fn record() -> Vec<u8> {
    vec![
        1, 0x64, 0, 0x0A, 0xFF, 0xE1, 0, 4, 0x67, 0x64, 0, 0x0A, 1, 0, 2, 0x68, 0xEB,
    ]
}

/// A frame of one NAL unit with a 4-byte length.
fn sample(unit: &[u8]) -> Vec<u8> {
    [(unit.len() as u32).to_be_bytes().to_vec(), unit.to_vec()].concat()
}

/// What the writer makes of that frame: a delimiter, the parameter sets before a keyframe,
/// and the unit.
fn access_unit(unit: &[u8], keyframe: bool) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, 0x09, 0xF0];
    if keyframe {
        out.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x64, 0, 0x0A, 0, 0, 0, 1, 0x68, 0xEB]);
    }
    let start: &[u8] = if keyframe && unit[0] & 0x1F == 5 {
        &[0, 0, 1]
    } else {
        &[0, 0, 0, 1]
    };
    [out, start.to_vec(), unit.to_vec()].concat()
}

/// H.264 on 0x100, AAC LC at 48 kHz in stereo in French on 0x101, AC-3 on 0x102.
fn setups() -> Vec<StreamSetup> {
    vec![
        StreamSetup {
            pid: 0x100,
            codec: Codec::H264 { record: record() },
            language: None,
        },
        StreamSetup {
            pid: 0x101,
            codec: Codec::Aac {
                config: vec![0x11, 0x90],
            },
            language: Some(*b"fra"),
        },
        StreamSetup {
            pid: 0x102,
            codec: Codec::Ac3,
            language: None,
        },
    ]
}

fn frame(stream: usize, pts: i64, dts: i64, keyframe: bool, data: &[u8]) -> Frame<'_> {
    Frame {
        stream,
        pts,
        dts,
        keyframe,
        data,
    }
}

fn payloads(ts: &[u8], pid: u16) -> Vec<Payload> {
    let parsed = read(ts, &Limits::default()).unwrap();
    let all = first_payloads(ts, &parsed, 1_000, &Limits::default()).unwrap();
    all.into_iter().filter(|p| p.pid == pid).collect()
}

const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x00];
const P: &[u8] = &[0x41, 0x9A, 0x02];

/// Two chunks: each a keyframe and a P-frame, with AAC and AC-3 frames between.
fn two_chunks() -> Vec<Vec<u8>> {
    let mut w = Writer::new(&setups()).unwrap();
    let (idr, p) = (sample(IDR), sample(P));
    let mut chunks = Vec::new();
    for (k, base) in [0_i64, 90_000].into_iter().enumerate() {
        let mut out = Vec::new();
        w.start_chunk(&mut out);
        w.write_frame(&frame(0, base + 3_750, base - 3_750, true, &idr), &mut out)
            .unwrap();
        for i in 0..4 {
            let t = base - 1_920 + i * 1_920;
            w.write_frame(&frame(1, t, t, true, &[k as u8, i as u8, 0x21]), &mut out)
                .unwrap();
            w.write_frame(&frame(2, t, t, true, &[0x0B, 0x77, i as u8]), &mut out)
                .unwrap();
        }
        w.write_frame(&frame(0, base, base, false, &p), &mut out)
            .unwrap();
        w.end_chunk(&mut out);
        chunks.push(out);
    }
    chunks
}

#[test]
fn chunks_read_back_with_their_streams_frames_and_times() {
    let chunks = two_chunks();
    let joined = chunks.concat();
    let ts = read(&joined[..], &Limits::default()).unwrap();
    let program = &ts.programs[0];
    assert_eq!(
        (program.number, program.map_pid, program.clock_pid),
        (1, 0x1000, 0x100)
    );
    let kinds: Vec<_> = program
        .streams
        .iter()
        .map(|s| (s.pid, s.stream_type))
        .collect();
    assert_eq!(kinds, [(0x100, 0x1B), (0x101, 0x0F), (0x102, 0x81)]);
    assert_eq!(program.streams[1].language.as_deref(), Some("fra"));
    assert_eq!(program.streams[2].registration, Some(*b"AC-3"));

    // The reader ends a video PES packet, which has no length, when the next one starts, so
    // the last isn't listed.
    let video = payloads(&joined, 0x100);
    let times: Vec<_> = video.iter().map(|p| (p.pts, p.dts)).collect();
    assert_eq!(
        times,
        [
            (Some(129_750), Some(122_250)),
            (Some(126_000), None),
            (Some(219_750), Some(212_250)),
        ]
    );
    assert_eq!(video[0].data, access_unit(IDR, true));
    assert_eq!(video[1].data, access_unit(P, false));

    // Each chunk's four AAC frames in one PES packet, each after its ADTS header.
    let aac = payloads(&joined, 0x101);
    assert_eq!(aac.len(), 2);
    assert_eq!((aac[1].pts, aac[1].dts), (Some(214_080), None));
    let headers = pieria_headers::aac::parse_adts(&aac[0].data).unwrap();
    assert_eq!(
        (headers.frame_length, headers.sample_rate, headers.channels),
        (10, 48_000, Some(2))
    );
    assert_eq!(&aac[1].data[7..10], &[1, 0, 0x21]);
    assert_eq!(aac[1].data.len(), 4 * 10);
    let ac3 = payloads(&joined, 0x102);
    assert_eq!(
        ac3[0].data,
        [0x0B, 0x77, 0, 0x0B, 0x77, 1, 0x0B, 0x77, 2, 0x0B, 0x77, 3]
    );
}

#[test]
fn each_chunk_stands_alone_and_counters_run_on_across_them() {
    let chunks = two_chunks();
    for chunk in &chunks {
        let ts = read(&chunk[..], &Limits::default()).unwrap();
        let points = random_access_points(&chunk[..], &ts, 0x100, &Limits::default()).unwrap();
        assert_eq!(
            points[0].offset,
            2 * PACKET as u64,
            "the keyframe right after the tables"
        );
    }
    let joined = chunks.concat();
    let mut last: std::collections::HashMap<u16, u8> = Default::default();
    for p in joined.chunks(PACKET) {
        let pid = u16::from_be_bytes([p[1] & 0x1F, p[2]]);
        let counter = p[3] & 0x0F;
        if let Some(previous) = last.insert(pid, counter) {
            assert_eq!(counter, (previous + 1) % 16, "on {pid:#x}");
        }
    }
    assert_eq!(last.len(), 5, "tables, video and two audio streams");
}

/// The clock references on video packets that start a PES packet, in order.
fn clock_references(ts: &[u8]) -> Vec<Option<u64>> {
    ts.chunks(PACKET)
        .filter(|p| p[1] & 0x40 != 0 && u16::from_be_bytes([p[1] & 0x1F, p[2]]) == 0x100)
        .map(|p| {
            let with_pcr = p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0;
            with_pcr.then(|| {
                let b: [u8; 5] = p[6..11].try_into().unwrap();
                (u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) << 1)
                    | u64::from(b[4] >> 7)
            })
        })
        .collect()
}

#[test]
fn clock_references_skip_frames_before_zero_but_not_keyframes() {
    let mut w = Writer::new(&setups()).unwrap();
    let mut out = Vec::new();
    let p = sample(P);
    w.write_frame(&frame(0, 0, -7_470, true, &sample(IDR)), &mut out)
        .unwrap();
    for dts in [-3_690, 0, 3_780] {
        w.write_frame(&frame(0, dts + 7_000, dts, false, &p), &mut out)
            .unwrap();
    }
    // Before the clock wraps: a keyframe at -1.4 s - 0.7 s comes out below zero.
    w.write_frame(&frame(0, 0, -MUX_DELAY - 1, true, &p), &mut out)
        .unwrap();
    assert_eq!(
        clock_references(&out),
        [
            Some(55_530),
            None,
            Some(63_000),
            Some(66_780),
            Some((1 << 33) - 63_001)
        ]
    );
}

#[test]
fn audio_packets_hold_up_to_2930_bytes_and_a_third_of_a_second() {
    let mut w = Writer::new(&setups()).unwrap();
    let mut out = Vec::new();
    w.start_chunk(&mut out);
    for (i, size) in [976, 976, 976, 977, 977, 977].into_iter().enumerate() {
        w.write_frame(
            &frame(2, i as i64, i as i64, true, &vec![0; size]),
            &mut out,
        )
        .unwrap();
    }
    for dts in [100_000, 131_499, 131_500, 131_000] {
        w.write_frame(&frame(2, dts, dts, true, &[1]), &mut out)
            .unwrap();
    }
    w.end_chunk(&mut out);
    let sizes: Vec<_> = payloads(&out, 0x102).iter().map(|p| p.data.len()).collect();
    // 3 × 976 = 2928 fit; 977 more doesn't, nor a third 977 after two; 31,500 ticks after a
    // packet's first frame starts a new one, and so does a frame earlier than the first.
    assert_eq!(sizes, [2928, 1954, 977, 2, 1, 1]);
}

#[test]
fn odd_frames_are_refused_or_written_without_panicking() {
    let mut w = Writer::new(&setups()).unwrap();
    let mut out = Vec::new();
    assert!(w.write_frame(&frame(0, 0, 0, true, &[]), &mut out).is_err());
    assert!(
        w.write_frame(&frame(0, 0, 0, true, &[0, 0, 0, 0]), &mut out)
            .is_err()
    );
    assert!(
        w.write_frame(&frame(3, 0, 0, true, &[1]), &mut out)
            .is_err()
    );
    assert!(
        w.write_frame(&frame(1, 0, 0, true, &vec![0; 8_185]), &mut out)
            .is_err()
    );
    assert!(
        w.write_frame(&frame(2, 0, 0, true, &vec![0; 65_528]), &mut out)
            .is_err()
    );
    assert!(out.is_empty(), "nothing written for a refused frame");
    // An empty audio frame, the largest of each kind, times at the ends of the range and
    // around the 33-bit wrap.
    w.start_chunk(&mut out);
    w.write_frame(&frame(1, 0, 0, true, &[]), &mut out).unwrap();
    w.write_frame(&frame(1, 1, 1, true, &vec![2; 8_184]), &mut out)
        .unwrap();
    w.write_frame(&frame(2, 0, 0, true, &vec![3; 65_527]), &mut out)
        .unwrap();
    let big = sample(&[&[0x65][..], &vec![4; 3_000_000]].concat());
    let edge = (1 << 33) - MUX_DELAY;
    w.write_frame(&frame(0, edge - 1, edge - 2, true, &big), &mut out)
        .unwrap();
    for t in [edge, i64::MAX, i64::MIN, -1] {
        w.write_frame(&frame(0, t, t, false, &sample(P)), &mut out)
            .unwrap();
        w.write_frame(&frame(2, t, t, true, &[5]), &mut out)
            .unwrap();
    }
    w.end_chunk(&mut out);
    assert_eq!(out.len() % PACKET, 0);
    let video = payloads(&out, 0x100);
    assert_eq!(
        (video[0].pts, video[0].dts),
        (Some((1 << 33) - 1), Some((1 << 33) - 2))
    );
    assert_eq!(video[0].data.len(), 6 + 14 + 3 + 3_000_001);
    assert_eq!(video[1].pts, Some(0), "wrapped");
    let ac3 = payloads(&out, 0x102);
    assert_eq!(ac3[0].data.len(), 65_527);
    let aac = payloads(&out, 0x101);
    assert_eq!(
        aac.iter().map(|p| p.data.len()).collect::<Vec<_>>(),
        [7, 8_191]
    );
}

#[test]
fn refuses_setups_it_cant_write() {
    let mut no_video = setups();
    no_video.remove(0);
    let mut taken = setups();
    taken[2].pid = 0x101;
    let mut map_pid = setups();
    map_pid[1].pid = 0x1000;
    let mut low = setups();
    low[0].pid = 0x0F;
    let mut language = setups();
    language[1].language = Some(*b"FR ");
    let mut ld = setups();
    ld[1].codec = Codec::Aac {
        config: vec![0x2E, 0x10],
    };
    let mut record = setups();
    record[0].codec = Codec::H264 { record: vec![1] };
    let mut many = setups();
    many.extend((0..20).map(|i| StreamSetup {
        pid: 0x200 + i,
        codec: Codec::Ac3,
        language: Some(*b"eng"),
    }));
    for streams in [no_video, taken, map_pid, low, language, ld, record, many] {
        assert!(Writer::new(&streams).is_err(), "{streams:?}");
    }
}

#[test]
fn mp3_stream_types_follow_the_rate() {
    for (rate, stream_type) in [
        (48_000, 0x03),
        (32_000, 0x03),
        (24_000, 0x04),
        (8_000, 0x04),
    ] {
        let mut s = setups();
        s[2].codec = Codec::Mp3 { sample_rate: rate };
        let mut out = Vec::new();
        let mut w = Writer::new(&s).unwrap();
        w.start_chunk(&mut out);
        w.write_frame(&frame(0, 0, 0, true, &sample(IDR)), &mut out)
            .unwrap();
        let ts = read(&out[..], &Limits::default()).unwrap();
        assert_eq!(ts.programs[0].streams[2].stream_type, stream_type, "{rate}");
    }
}

/// Each PES packet's first transport packet on `pid`: its adaptation field's flags and its clock
/// reference's base, if any.
fn pes_starts(ts: &[u8], pid: u16) -> Vec<(u8, Option<u64>)> {
    ts.chunks(PACKET)
        .filter(|p| p[1] & 0x40 != 0 && u16::from_be_bytes([p[1] & 0x1F, p[2]]) == pid)
        .map(|p| {
            let flags = if p[3] & 0x20 != 0 && p[4] > 0 {
                p[5]
            } else {
                0
            };
            let pcr = (flags & 0x10 != 0).then(|| {
                let b: [u8; 5] = p[6..11].try_into().unwrap();
                (u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) << 1)
                    | u64::from(b[4] >> 7)
            });
            (flags, pcr)
        })
        .collect()
}

#[test]
fn audio_alone_carries_the_clock_on_every_pes_packet() {
    // AAC on 0x100, as ffmpeg numbers a lone stream: the map names it as the clock's, and every
    // PES packet starts with a random access flag and a clock reference 0.7 s behind its time,
    // before zero too, unlike video.
    let setup = StreamSetup {
        pid: 0x100,
        codec: Codec::Aac {
            config: vec![0x11, 0x90],
        },
        language: Some(*b"fra"),
    };
    let mut w = Writer::new(std::slice::from_ref(&setup)).unwrap();
    let mut out = Vec::new();
    w.start_chunk(&mut out);
    for dts in [-1_920, 0, 1_920, 40_000, 41_920] {
        w.write_frame(&frame(0, dts, dts, true, &[0x21; 200]), &mut out)
            .unwrap();
    }
    w.end_chunk(&mut out);
    let ts = read(&out[..], &Limits::default()).unwrap();
    assert_eq!(ts.programs[0].clock_pid, 0x100);
    assert_eq!(ts.programs[0].streams.len(), 1);
    assert_eq!(ts.programs[0].streams[0].language.as_deref(), Some("fra"));
    // -1,920 to 1,920 share a packet; 40,000 is 0.35 s or more after its first frame.
    assert_eq!(
        pes_starts(&out, 0x100),
        [(0x50, Some(61_080)), (0x50, Some(103_000))]
    );
    let times: Vec<_> = payloads(&out, 0x100).iter().map(|p| p.pts).collect();
    assert_eq!(times, [Some(124_080), Some(166_000)]);
}

#[test]
fn refuses_several_audio_streams_without_video() {
    let audio = setups().split_off(1);
    assert_eq!(audio.len(), 2);
    assert!(Writer::new(&audio).is_err());
    assert!(Writer::new(&audio[..1]).is_ok());
    assert!(Writer::new(&[]).is_err());
}

#[test]
fn whole_access_units_are_written_as_they_are_after_a_delimiter() {
    for (hevc, delimiter, stream_type) in [
        (false, &[0, 0, 0, 1, 9, 0xF0][..], 0x1B),
        (true, &[0, 0, 0, 1, 0x46, 1, 0x50], 0x24),
    ] {
        let setup = |pid, codec| StreamSetup {
            pid,
            codec,
            language: None,
        };
        let setups = [setup(256, Codec::AnnexB { hevc }), setup(257, Codec::Adts)];
        let mut writer = Writer::new(&setups).unwrap();
        let bare = [0, 0, 1, 0x26, 1, 0x80];
        let with = [delimiter, &bare].concat();
        let mut out = Vec::new();
        writer.start_chunk(&mut out);
        for (pts, data) in [(0, &bare[..]), (3600, &with)] {
            writer
                .write_frame(&frame(0, pts, pts, true, data), &mut out)
                .unwrap();
        }
        let adts = [0xFF, 0xF1, 0x4C, 0x80, 1, 0x1F, 0xFC, 5];
        writer
            .write_frame(&frame(1, 0, 0, true, &adts), &mut out)
            .unwrap();
        writer.end_chunk(&mut out);
        let video = payloads(&out, 256);
        assert!(video.iter().all(|p| p.data == with), "{video:?}");
        assert_eq!(payloads(&out, 257)[0].data, adts);
        let ts = crate::read(out.as_slice(), &pieria_core::Limits::default()).unwrap();
        let types: Vec<u8> = ts.programs[0]
            .streams
            .iter()
            .map(|s| s.stream_type)
            .collect();
        assert_eq!(types, [stream_type, 0x0F]);
    }
}
