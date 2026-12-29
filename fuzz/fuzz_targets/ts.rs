//! Reads any bytes as an MPEG transport stream, then every stream's random access points and
//! first payloads, every payload of each stream, and from halfway its payloads and first time:
//! nothing panics, packets are 188 or 192
//! bytes, every access point lies inside the data where a sync byte is, and at a multiple of the
//! packets' length if every packet lies at one, payloads come from
//! listed streams, in file order, each no larger than the data, and those marked as random
//! access points are among the points. The strict reader of short clips, given the same bytes,
//! doesn't panic either, and its payloads lie on packet boundaries and hold no more than the data.
//!
//! Then writes them: the first bytes as an H.264 configuration record, then as an HEVC one, and
//! an AAC AudioSpecificConfig, the rest as frames of each stream with times from the data, and
//! again the AAC frames alone, whose packets carry the clock. Nothing panics, and what's written is
//! whole packets that, three or more, read back as a transport stream.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::ops::ControlFlow;

use pieria_ts::{
    Codec, Frame, StreamSetup, Writer, avc_clip, each_payload, each_payload_between,
    first_payloads, first_pts_between, random_access_points, read,
};

fuzz_target!(|data: &[u8]| {
    write(data);
    let limits = Limits::default();
    let _ = pieria_ts::hevc_window(data, &limits, false, false);
    if let Ok((map, _)) = pieria_ts::avc_window(data, &limits, false, false) {
        let _ = map.clock(data);
    }
    if let Ok(tracks) = avc_clip(data, &limits) {
        let payloads = || tracks.iter().flatten();
        assert!(payloads().all(|p| p.offset % 192 == 0 && p.offset < data.len() as u64));
        assert!(payloads().map(|p| p.data.len()).sum::<usize>() < data.len());
    }
    let Ok(ts) = read(data, &limits) else {
        return;
    };
    assert!(ts.packet_size == 188 || ts.packet_size == 192);
    // Where bytes were lost or added the packets after them lie anywhere.
    let size = ts.packet_size as usize;
    let synced = |at: usize| data.get(at + ts.prefix as usize) == Some(&0x47);
    let whole = (0..data.len() / size).all(|n| synced(n * size));
    let starts = |at: u64| synced(at as usize) && (!whole || at % ts.packet_size == 0);
    if let Ok(payloads) = first_payloads(data, &ts, 2, &limits) {
        let pids: Vec<u16> = ts
            .programs
            .iter()
            .flat_map(|p| &p.streams)
            .map(|s| s.pid)
            .collect();
        assert!(payloads.iter().all(|p| pids.contains(&p.pid)));
        assert!(payloads.windows(2).all(|w| w[0].offset <= w[1].offset));
    }
    for stream in ts.programs.iter().flat_map(|p| &p.streams) {
        let mut last = None;
        let _ = each_payload(data, &ts, stream.pid, &limits, |p| {
            assert_eq!(p.pid, stream.pid);
            assert!(last.is_none_or(|at| at < p.offset));
            assert!(starts(p.offset) && p.data.len() <= data.len());
            last = Some(p.offset);
            Ok(ControlFlow::Continue(()))
        });
        let points = random_access_points(data, &ts, stream.pid, &limits);
        if let Ok(points) = &points {
            for point in points {
                assert!(starts(point.offset));
                assert!(point.offset < data.len() as u64);
            }
        }
        // From halfway: a stretch's payloads start within it, a payload marked as a random
        // access point is one of the points, and a look finds the first's time, if it has one.
        let half = data.len() as u64 / 2;
        let mut first = None;
        let _ = each_payload_between(
            data,
            &ts,
            stream.pid,
            half..u64::MAX,
            &limits,
            |p, marked| {
                assert!(p.offset + ts.packet_size > half);
                if let (true, Ok(points)) = (marked, &points) {
                    assert!(points.iter().any(|point| point.offset == p.offset));
                }
                first = first.or(Some(p.pts));
                Ok(ControlFlow::Continue(()))
            },
        );
        let look = first_pts_between(data, &ts, stream.pid, half..u64::MAX);
        if let (Some(pts), Ok(found)) = (first.flatten(), look) {
            assert!(
                found.is_some(),
                "a payload with a time {pts} the look didn't find"
            );
        }
    }
});

/// Writes `data` as described above. Its first byte gives the record's length and its second
/// the config's, both taken from what follows; each frame after them is a stream number, a
/// keyframe flag, a time and a 2-byte length.
fn write(data: &[u8]) {
    let [record_len, config_len, rest @ ..] = data else {
        return;
    };
    let (record, rest) = rest.split_at(usize::from(*record_len).min(rest.len()));
    let (config, rest) = rest.split_at(usize::from(*config_len).min(rest.len()));
    for video in [
        Codec::H264 {
            record: record.to_vec(),
        },
        Codec::Hevc {
            record: record.to_vec(),
        },
    ] {
        write_with(video, config, rest);
    }
}

/// Writes the frames in `rest` with `video` as the first stream, then the AAC frames alone.
fn write_with(video: Codec, config: &[u8], rest: &[u8]) {
    let setups = [
        StreamSetup {
            pid: 0x100,
            codec: video,
            language: None,
        },
        StreamSetup {
            pid: 0x101,
            codec: Codec::Aac {
                config: config.to_vec(),
            },
            language: Some(*b"fra"),
        },
        StreamSetup {
            pid: 0x102,
            codec: Codec::Ac3,
            language: None,
        },
    ];
    for alone in [false, true] {
        let streams = if alone { &setups[1..2] } else { &setups[..] };
        let Ok(writer) = Writer::new(streams) else {
            return;
        };
        write_frames(writer, rest, alone);
    }
}

/// Writes the frames in `rest` with `writer`; with `alone`, only the AAC frames, as stream 0.
fn write_frames(mut writer: Writer, mut rest: &[u8], alone: bool) {
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    while let [stream, key, t0, t1, t2, t3, l0, l1, tail @ ..] = rest {
        let len = usize::from(u16::from_be_bytes([*l0, *l1])).min(tail.len());
        let (body, after) = tail.split_at(len);
        let time = i64::from(i32::from_be_bytes([*t0, *t1, *t2, *t3])) << 2;
        let stream = usize::from(*stream % 4);
        let stream = match alone {
            false => stream,
            true if stream == 1 => 0,
            true => {
                rest = after;
                continue;
            }
        };
        let frame = Frame {
            stream,
            pts: time,
            dts: time,
            keyframe: *key & 1 == 1,
            data: body,
        };
        let _ = writer.write_frame(&frame, &mut out);
        if *key & 2 == 2 {
            writer.end_chunk(&mut out);
            writer.start_chunk(&mut out);
        }
        rest = after;
    }
    writer.end_chunk(&mut out);
    assert_eq!(out.len() % 188, 0);
    // The reader wants three packets in a row to know the stream; the tables are two.
    if out.len() >= 3 * 188 {
        assert!(read(&out[..], &Limits::default()).is_ok());
    }
}
