//! Reads any bytes as a Matroska, MP4, AVI or ASF file and copies its first video stream and the audio
//! after it into segments at its keyframes, from the start and from its second keyframe, and
//! writes the chunks as fMP4 and MPEG-TS where the streams allow, Dolby Vision profile 7 rewritten
//! as profile 8.1 on the way: nothing panics, segments never
//! go back, a copy from a later keyframe never places a frame in an earlier segment, and every
//! frame placed comes out of the chunks.
//!
//! Then copies its first audio stream alone into MPEG-TS segments, from the start and from the
//! second, at starts taken from the data: nothing panics, segments never go back, none comes
//! before the first asked for, each is whole transport packets, and the bytes held at once stay
//! within `HELD_AT_MOST`.
//!
//! And reads its first video stream as the elementary stream a decoder takes: nothing panics,
//! every unit is a non-empty part of its frame, no Dolby Vision RPU or enhancement layer unit
//! comes through, and a Dolby Vision profile 5 stream is refused.
//!
//! And copies every stream of a Matroska or MP4 file into Matroska: nothing panics, and a copy
//! that's made reads back with a track for each stream and frames only of those tracks.

#![no_main]

use std::io::Cursor;
use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_probe::{Container, Details};
use pieria_probe::Report;
use pieria_remux::{
    AudioTs, Chunker, Elementary, HELD_AT_MOST, File, Fmp4, Segmenter, Streams, To81, Tracks, Ts,
    clocks, each_audio_packet, each_packet, each_video_frame, start_at, audio_samples,
    to_matroska,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(report) = pieria_probe::probe(data, &limits) else {
        return;
    };
    audio_only(data, &report, &limits);
    into_matroska(data, &report, &limits);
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
    let audio_stream = report
        .streams
        .iter()
        .find(|s| matches!(s.details, Details::Audio(_)));
    let audio = audio_stream.map(|s| s.id);
    let tracks = Tracks {
        video: report.streams[index].id,
        audio,
        reorder_frames: video.reorder_frames.unwrap_or(0).min(16),
        frame_rate: video.frame_rate.unwrap_or((24, 1)),
        audio_samples: audio_stream.and_then(audio_samples),
    };
    let (mkv, movie, avi, avi_index, asf);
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
        Container::Avi => {
            let Ok(a) = pieria_avi::read(data, &limits) else {
                return;
            };
            let Ok(i) = pieria_avi::read_index(data, &a, &limits) else {
                return;
            };
            (avi, avi_index) = (a, i);
            File::Avi(&avi, &avi_index)
        }
        Container::Asf => {
            let Ok(a) = pieria_asf::read(data, &limits) else {
                return;
            };
            asf = a;
            File::Asf(&asf)
        }
        // No index to copy from, or a file of one audio stream.
        Container::MpegTs
        | Container::MpegPs
        | Container::Ogg
        | Container::Flac
        | Container::Wave
        | Container::Aiff
        | Container::WavPack
        | Container::Ape
        | Container::Musepack
        | Container::Mp3
        | Container::Adts
        | Container::Ac3
        | Container::Eac3
        | Container::Dts
        | Container::TrueHd => return,
    };
    elementary(data, &file, &report.streams[index], &limits);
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
    let streams = Streams {
        video: &report.streams[index],
        audio: audio_stream,
        dolby_vision: true,
        dolby_vision_to_81: true,
    };
    let mut fmp4 = Fmp4::new(data, &file, &tracks, &streams, 10_000_000_000, &limits).ok();
    let mut ts = Ts::new(data, &file, &tracks, &streams, 0, &limits).ok();
    if let Some(f) = &fmp4 {
        let _ = f.init();
    }
    // Exercise the host HEVC map, sample checks and first segment on the
    // same arbitrary headers and frames as the local writer.
    let host = Streams {
        dolby_vision: matches!(&streams.video.details, Details::Video(v) if v.dolby_vision.is_some()),
        dolby_vision_to_81: false,
        ..streams
    };
    let mut hevc = pieria_remux::HevcFragment::new(data, &file, &tracks, &host, &limits).ok();
    if let Some(h) = &hevc {
        let _ = h.init();
    }
    // The AVC one takes its audio apart from the file, so give it one frame of that.
    let alone = Tracks { audio: None, ..tracks };
    let host = Streams { audio: None, dolby_vision: false, ..host };
    let mut avc = pieria_remux::AvcFragment::new(data, &file, &alone, &host, &limits, None).ok();
    if let Some(a) = &avc {
        let _ = a.init();
    }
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
        let mut to_81 = To81::new(&file, &tracks, &streams).ok().flatten();
        let mut segmenter = Segmenter::new(starts.clone(), first, clocks);
        let mut chunker = Chunker::new();
        let (mut placed, mut chunked) = (0usize, 0usize);
        let mut last = first;
        let mut seen = 0u32;
        let mut write = |chunks: Vec<pieria_remux::Chunk>| {
            for mut chunk in chunks {
                chunked += chunk.video.len() + chunk.audio.len();
                if let Some(f) = fmp4.as_mut() {
                    let _ = f.fragment(&chunk);
                }
                if let Some(t) = ts.as_mut() {
                    let _ = t.chunk(&chunk);
                }
                if let Some(h) = hevc.take() {
                    let _ = h.fragment(chunk, 1);
                } else if let Some(a) = avc.take() {
                    let data = vec![0; 8];
                    chunk.audio =
                        vec![pieria_remux::Frame { pts: 0, dts: 0, duration: 1024, keyframe: true, data }];
                    let _ = a.fragment(chunk, 1);
                }
            }
        };
        let _ = each_packet(data, &file, &tracks, start, &limits, |mut p| {
            if let Some(t) = &mut to_81 {
                t.packet(&mut p)?;
            }
            for (segment, packet) in segmenter.push(p) {
                assert!(segment >= last);
                last = segment;
                placed += 1;
                write(chunker.push(segment, packet));
            }
            seen += 1;
            Ok(if seen < 100_000 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        });
        for (segment, packet) in segmenter.finish() {
            assert!(segment >= last);
            last = segment;
            placed += 1;
            write(chunker.push(segment, packet));
        }
        write(chunker.finish());
        assert_eq!(placed, chunked);
    }
});

/// Copies every stream into Matroska and reads the copy back.
fn into_matroska(data: &[u8], report: &Report, limits: &Limits) {
    let (mkv, movie);
    let file = match report.container {
        Container::Matroska | Container::WebM => {
            let Ok(m) = pieria_mkv::read(data, limits) else {
                return;
            };
            mkv = m;
            File::Matroska(&mkv)
        }
        Container::Mp4 | Container::QuickTime => {
            let Ok(m) = pieria_mp4::read(data, limits) else {
                return;
            };
            movie = m;
            File::Mp4(&movie)
        }
        _ => return,
    };
    let streams: Vec<usize> = (0..report.streams.len()).collect();
    let Ok(out) = to_matroska(data, &file, report, &streams, Cursor::new(Vec::new()), limits)
    else {
        return;
    };
    let out = out.into_inner();
    let copy = pieria_mkv::read(&out[..], limits).expect("a copy reads back");
    assert_eq!(copy.tracks.len(), streams.len());
    let numbers: Vec<u64> = copy.tracks.iter().map(|t| t.number).collect();
    let mut seen = 0u32;
    pieria_mkv::each_frame(&out[..], &copy, &numbers, None, limits, |f| {
        assert!(numbers.contains(&f.track));
        seen += 1;
        Ok(if seen < 100_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    })
    .expect("a copy's frames read back");
}

/// Copies the first audio stream alone, as described above.
fn audio_only(data: &[u8], report: &Report, limits: &Limits) {
    let Some(stream) = report
        .streams
        .iter()
        .find(|s| matches!(s.details, Details::Audio(_)))
    else {
        return;
    };
    let (mkv, movie, avi, avi_index);
    let file = match report.container {
        Container::Matroska | Container::WebM => {
            let Ok(m) = pieria_mkv::read(data, limits) else {
                return;
            };
            mkv = m;
            File::Matroska(&mkv)
        }
        Container::Mp4 | Container::QuickTime => {
            let Ok(m) = pieria_mp4::read(data, limits) else {
                return;
            };
            movie = m;
            File::Mp4(&movie)
        }
        Container::Avi => {
            let Ok(a) = pieria_avi::read(data, limits) else {
                return;
            };
            let Ok(i) = pieria_avi::read_index(data, &a, limits) else {
                return;
            };
            (avi, avi_index) = (a, i);
            File::Avi(&avi, &avi_index)
        }
        // No index to copy from, or a file of one audio stream.
        Container::MpegTs
        | Container::MpegPs
        | Container::Asf
        | Container::Ogg
        | Container::Flac
        | Container::Wave
        | Container::Aiff
        | Container::WavPack
        | Container::Ape
        | Container::Musepack
        | Container::Mp3
        | Container::Adts
        | Container::Ac3
        | Container::Eac3
        | Container::Dts
        | Container::TrueHd => return,
    };
    // Starts every 2^k ms from the data's first byte, so they rise.
    let step = 1_000_000i64 << (data.first().copied().unwrap_or(0) % 14);
    let starts: Vec<i64> = (0..64).map(|n| (n - 1) * step).collect();
    for first in [0, 1] {
        let Ok(mut ts) = AudioTs::new(&file, stream.id, stream, &starts, first, 0) else {
            return;
        };
        let mut last = first;
        let mut check = |segment: usize, bytes: &[u8]| {
            assert!(segment >= last);
            assert_eq!(bytes.len() % 188, 0);
            last = segment;
        };
        let mut seen = 0u32;
        let _ = each_audio_packet(data, &file, stream.id, limits, |p| {
            let step = ts.push(&p)?;
            if let Some(e) = &step.ended {
                check(e.segment, e.bytes);
            }
            if let Some((segment, bytes)) = step.bytes {
                check(segment, bytes);
            }
            assert!(ts.held() <= HELD_AT_MOST);
            seen += 1;
            Ok(if seen < 100_000 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            })
        });
        if let Ok(e) = ts.finish() {
            check(e.segment, e.bytes);
        }
    }
}

/// Reads the video stream `stream` as its elementary stream, as described above.
fn elementary(data: &[u8], file: &File<'_>, stream: &pieria_probe::Stream, limits: &Limits) {
    let dolby_vision = match &stream.details {
        Details::Video(v) => v.dolby_vision.as_ref(),
        _ => None,
    };
    let Ok(e) = Elementary::new(file, stream) else {
        return;
    };
    assert!(dolby_vision.is_none_or(|d| d.profile != 5));
    let (num, den) = e.tick();
    assert!(num > 0 && den > 0);
    assert!(e.config().iter().all(|u| !u.is_empty()));
    let mut seen = 0u32;
    let _ = each_video_frame(data, file, stream.id, limits, |f| {
        if let Ok(units) = e.units(&f.data) {
            let bytes: usize = units.iter().map(|u| u.len()).sum();
            assert!(bytes <= f.data.len());
            for unit in units {
                assert!(!unit.is_empty());
                let start = unit.as_ptr() as usize - f.data.as_ptr() as usize;
                assert!(start + unit.len() <= f.data.len());
                if e.is_hevc() && dolby_vision.is_some() {
                    assert!(!matches!((unit[0] >> 1) & 0x3F, 62 | 63));
                }
            }
        }
        seen += 1;
        Ok(if seen < 100_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    });
}
