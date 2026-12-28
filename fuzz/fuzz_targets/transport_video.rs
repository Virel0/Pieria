//! Reads any bytes as a transport or program stream and its first H.264, H.265 or MPEG-2 stream's
//! frames as `pieria transcode` reads them, from the start and from the keyframe before a time
//! taken from the last bytes: nothing panics; no more bytes come out than the file holds; the
//! keyframe found is shown at or before the time, and reading from it gives that keyframe first
//! and, in a transport stream, the last frames of the whole reading; every unit handed to a
//! decoder is a non-empty part of its frame.
//!
//! And copies a transport stream's first H.264 or H.265 stream with its first audio stream into
//! fMP4 and MPEG-TS as `pieria remux` does, from the start and from its last keyframe: nothing
//! panics, each track's times never fall, and the pictures of the later copy are the last of the
//! full one's.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{Codec, Container, Details};
use pieria_remux::{
    Chunker, Elementary, File, Fmp4, Form, Role, Segmenter, Start, Streams, Tracks, Ts, clocks, each_packet,
    each_transport_packet, program_rises, program_start, transport_copy_start, transport_rises, transport_start,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let file = data;
    let Some(time) = file.last_chunk::<8>() else {
        return;
    };
    let Ok(report) = pieria_probe::probe(file, &limits) else {
        return;
    };
    let Some(stream) = report.streams.iter().find(|s| {
        matches!(s.details, Details::Video(_)) && matches!(s.codec, Codec::H264 | Codec::Hevc | Codec::Mpeg2Video)
    }) else {
        return;
    };
    let (ts, ps);
    let read = match report.container {
        Container::MpegTs => {
            let Ok(read) = pieria_ts::read(file, &limits) else {
                return;
            };
            ts = read;
            let _ = transport_rises(file, &ts, stream.id);
            copies(file, &ts, &report, stream);
            File::Ts(&ts)
        }
        Container::MpegPs => {
            let Ok(read) = pieria_ts::ps::read(file, &limits) else {
                return;
            };
            ps = read;
            let _ = program_rises(&ps);
            File::Ps(&ps)
        }
        _ => return,
    };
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
    let found = match &read {
        File::Ts(ts) => transport_start(file, ts, stream.id, time, &limits),
        File::Ps(ps) => program_start(file, ps, stream.id, time, &limits),
        _ => return,
    };
    let Ok(Some(start)) = found else {
        return;
    };
    assert!(start.keyframe_pts <= time);
    let later = frames(Some(start));
    if matches!(read, File::Ps(_)) {
        // Its packets have no fixed place: a reading that starts midway in a damaged file may take
        // for a pack what a reading from the start has within a packet.
        if let Ok(later) = later {
            assert_eq!(later.first().map(|f| f.0), Some(start.keyframe_pts));
        }
        return;
    }
    let later = later.expect("the whole file read");
    assert_eq!(later.first().map(|f| f.0), Some(start.keyframe_pts));
    assert!(whole.ends_with(&later));
});

/// Copies `video` of `ts` beside its first audio stream.
fn copies(file: &[u8], ts: &pieria_ts::TransportStream, report: &pieria_probe::Report, video: &pieria_probe::Stream) {
    let limits = Limits::default();
    let audio = report.streams.iter().find(|s| matches!(s.details, Details::Audio(_)));
    let streams = Streams {
        video,
        audio,
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    let tracks = Tracks {
        video: video.id,
        audio: audio.map(|a| a.id),
        reorder_frames: 0,
        frame_rate: (25, 1),
        audio_samples: None,
    };
    let read = File::Ts(ts);
    let Ok(clocks) = clocks(&read, &tracks) else {
        return;
    };
    for form in [Form::Fmp4, Form::Ts] {
        let mut fmp4 = Fmp4::new(file, &read, &tracks, &streams, 10_000_000_000, &limits).ok();
        let mut muxer = Ts::new(file, &read, &tracks, &streams, 0, &limits).ok();
        let mut copy = |start: Option<Start>| {
            let mut segmenter = Segmenter::new(vec![0], 0, clocks).waiting_at_most(5);
            let mut chunker = Chunker::new().waiting_at_most(5, clocks);
            let mut pictures = Vec::new();
            let mut last = [i64::MIN; 2];
            let mut write = |chunk: pieria_remux::Chunk| {
                match form {
                    Form::Fmp4 => drop(fmp4.as_mut().map(|f| f.fragment(&chunk).map(<[u8]>::len))),
                    Form::Ts => drop(muxer.as_mut().map(|t| t.chunk(&chunk).map(<[u8]>::len))),
                }
            };
            let done = each_transport_packet(file, ts, (&tracks, &streams), (form, start), &limits, |p| {
                let last = &mut last[usize::from(p.role == Role::Audio)];
                assert!(p.dts >= *last, "a time that falls");
                *last = p.dts;
                if p.role == Role::Video {
                    pictures.push((p.pts, p.dts, p.keyframe));
                }
                for (segment, packet) in segmenter.push(p) {
                    chunker.push(segment, packet).into_iter().for_each(&mut write);
                }
                Ok(ControlFlow::Continue(()))
            });
            for (segment, packet) in segmenter.finish() {
                chunker.push(segment, packet).into_iter().for_each(&mut write);
            }
            chunker.finish().into_iter().for_each(&mut write);
            done.map(|()| pictures)
        };
        let Ok(whole) = copy(None) else {
            continue;
        };
        let Some(&(time, ..)) = whole.iter().rfind(|p| p.2) else {
            continue;
        };
        let Ok(start) = transport_copy_start(file, ts, video.id, time, &limits) else {
            continue;
        };
        if let Ok(later) = copy(Some(start)) {
            assert!(!later.is_empty() && whole.ends_with(&later));
        }
    }
}
