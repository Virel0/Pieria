//! Reads any bytes as a Matroska or MP4 file and copies its first video stream and the audio
//! after it into segments at its keyframes, from the start and from its second keyframe: nothing
//! panics, segments never go back, and a copy from a later keyframe never places a frame in an
//! earlier segment.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{Container, Details};
use pieria_remux::{File, Segmenter, Tracks, clocks, each_packet, start_at};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(report) = pieria_probe::probe(data, &limits) else {
        return;
    };
    let Some((index, video)) =
        report
            .streams
            .iter()
            .enumerate()
            .find_map(|(i, s)| match &s.details {
                Details::Video(v) => Some((i, v)),
                _ => None,
            })
    else {
        return;
    };
    let audio = report
        .streams
        .iter()
        .find(|s| matches!(s.details, Details::Audio(_)))
        .map(|s| s.id);
    let tracks = Tracks {
        video: report.streams[index].id,
        audio,
        reorder_frames: video.reorder_frames.unwrap_or(0).min(16),
        frame_rate: video.frame_rate.unwrap_or((24, 1)),
    };
    let (mkv, movie);
    let file = match report.container {
        Container::Matroska | Container::WebM => {
            let Ok(m) = pieria_mkv::read(data, &limits) else {
                return;
            };
            mkv = m;
            File::Matroska(&mkv)
        }
        Container::Mp4 | Container::QuickTime => {
            let Ok(m) = pieria_mp4::read(data, &limits) else {
                return;
            };
            movie = m;
            File::Mp4(&movie)
        }
        Container::MpegTs => return,
    };
    let Ok(clocks) = clocks(&file, &tracks) else {
        return;
    };
    let Ok(list) = pieria_probe::keyframes(data, &limits, Some(index)) else {
        return;
    };
    let scale = i128::from(clocks.0.timescale);
    let starts: Vec<i64> = list
        .keyframes
        .iter()
        .map(|k| i64::try_from(i128::from(k.pts_ns) * scale / 1_000_000_000).unwrap_or(0))
        .collect();
    for first in [0, 1] {
        let start = match first {
            0 => None,
            _ => match starts
                .get(1)
                .map(|&pts| start_at(data, &file, tracks.video, pts, &limits))
            {
                Some(Ok(start)) => Some(start),
                _ => return,
            },
        };
        let mut segmenter = Segmenter::new(starts.clone(), first, clocks);
        let mut last = first;
        let mut seen = 0u32;
        let _ = each_packet(data, &file, &tracks, start, &limits, |p| {
            for (segment, _) in segmenter.push(p) {
                assert!(segment >= last);
                last = segment;
            }
            seen += 1;
            Ok(if seen < 100_000 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        });
        for (segment, _) in segmenter.finish() {
            assert!(segment >= last);
            last = segment;
        }
    }
});
