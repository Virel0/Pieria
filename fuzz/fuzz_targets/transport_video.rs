//! Reads any bytes as a transport stream and its first H.264, H.265 or MPEG-2 stream's frames as
//! `pieria transcode` reads them, from the start and from the keyframe before a time taken from
//! the last bytes: nothing panics; no more bytes come out than the file holds; the keyframe found is
//! shown at or before the time, and reading from it gives the last frames of the whole reading,
//! that keyframe first; every unit handed to a decoder is a non-empty part of its frame.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{Codec, Container, Details};
use pieria_remux::{Elementary, File, Start, Tracks, each_packet, transport_rises, transport_start};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let file = data;
    let Some(time) = file.last_chunk::<8>() else {
        return;
    };
    let Ok(report) = pieria_probe::probe(file, &limits) else {
        return;
    };
    if report.container != Container::MpegTs {
        return;
    }
    let Some(stream) = report.streams.iter().find(|s| {
        matches!(s.details, Details::Video(_)) && matches!(s.codec, Codec::H264 | Codec::Hevc | Codec::Mpeg2Video)
    }) else {
        return;
    };
    let Ok(ts) = pieria_ts::read(file, &limits) else {
        return;
    };
    let _ = transport_rises(file, &ts, stream.id);
    let read = File::Ts(&ts);
    let elementary = Elementary::read(file, &read, stream, &limits);
    let tracks = Tracks {
        video: stream.id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (25, 1),
        audio_samples: None,
    };
    let frames = |start: Option<Start>| {
        let mut out: Vec<(i64, Vec<u8>)> = Vec::new();
        let done = each_packet(file, &read, &tracks, start, &limits, |p| {
            out.push((p.pts, p.data));
            Ok(ControlFlow::Continue(()))
        });
        done.map(|()| out)
    };
    let Ok(whole) = frames(None) else {
        return;
    };
    assert!(whole.iter().map(|(_, d)| d.len()).sum::<usize>() <= file.len());
    if let Ok(elementary) = &elementary {
        for (_, frame) in &whole {
            for unit in elementary.units(frame).unwrap_or_default() {
                assert!(!unit.is_empty() && frame.as_ptr_range().contains(&unit.as_ptr()));
            }
        }
    }
    // A time near the stream's, or anywhere on the clock.
    let time = i64::from_le_bytes(*time) >> 28;
    let Ok(Some(start)) = transport_start(file, &ts, stream.id, time, &limits) else {
        return;
    };
    assert!(start.keyframe_pts <= time);
    let later = frames(Some(start)).expect("the whole file read");
    assert_eq!(later.first().map(|f| f.0), Some(start.keyframe_pts));
    assert!(whole.ends_with(&later));
});
