use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::Limits;

use super::*;
use crate::transcode::audio::AudioFrame;
use crate::transcode::hls::Picture;
use crate::transcode::units::{ParameterSets, Sample};

const MS: i64 = 1_000_000;

/// The parameter sets of the committed 176x144 H.264 stream, so the record reads.
pub(crate) fn sets() -> ParameterSets {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-pyramid-176x144.h264");
    let stream = std::fs::read(path).unwrap();
    let mut sets = ParameterSets::default();
    for unit in pieria_headers::nal::annex_b(&stream) {
        match unit[0] & 0x1F {
            7 => sets.sps = sets.sps.take().or(Some(unit.to_vec())),
            8 => sets.pps = sets.pps.take().or(Some(unit.to_vec())),
            _ => {}
        }
    }
    sets
}

/// Pictures `first..first + count` 40 ms apart, a keyframe first, each one slice holding its
/// number.
pub(crate) fn pictures(first: u8, count: u8) -> Vec<Picture> {
    (first..first + count)
        .map(|n| Picture {
            ns: i64::from(n) * 40 * MS,
            sample: Sample {
                data: vec![0, 0, 0, 3, if n == first { 0x65 } else { 0x41 }, 0x88, n],
                keyframe: n == first,
            },
        })
        .collect()
}

fn audio_frames(first: i64, count: i64) -> Vec<AudioFrame> {
    (0..count)
        .map(|k| AudioFrame {
            samples: first + k * 1024,
            placed: first + k * 1024,
            lasts: 1024,
            data: vec![0x21, k as u8],
        })
        .collect()
}

#[test]
fn writes_one_file_with_its_movie_first_and_the_audio_lined_up() {
    let dir = std::env::temp_dir().join(format!("pieria-transcode-mp4-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.mp4");
    let mut file: Box<dyn Output> = Box::new(Mp4File::create(&path).unwrap());
    let audio = AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    };
    let video = VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: Some(([1, 1, 1], false)),
    };
    file.set_streams(video, Some(audio));
    let sets = sets();
    let (first, second) = (pictures(0, 10), pictures(10, 5));
    // 0.6 s of audio, its first frame 1,024 samples early.
    let frames = audio_frames(-1024, 30);
    let (a, b) = frames.split_at(19);
    file.write(
        &Segment {
            number: 0,
            pictures: &first,
            end_ns: 400 * MS,
            audio: a,
            ends: true,
        },
        &sets,
    )
    .unwrap();
    file.write(
        &Segment {
            number: 1,
            pictures: &second,
            end_ns: 600 * MS,
            audio: b,
            ends: true,
        },
        &sets,
    )
    .unwrap();
    file.finish().unwrap();
    assert!(!dir.join("out.mp4.samples.part").exists() && !dir.join("out.mp4.part").exists());
    let bytes = std::fs::read(&path).unwrap();
    // The movie box comes before the samples.
    let moov = bytes.windows(4).position(|w| w == b"moov").unwrap();
    let mdat = bytes.windows(4).position(|w| w == b"mdat").unwrap();
    assert!(moov < mdat);
    let limits = Limits::default();
    let movie = pieria_mp4::read(&bytes, &limits).unwrap();
    assert!(!movie.fragmented);
    assert_eq!(movie.tracks.len(), 2);
    let audio_track = &movie.tracks[1];
    assert_eq!(audio_track.edits[0].media_time, Some(1024));
    let mut video = Vec::new();
    let mut sound = 0;
    pieria_mp4::each_sample(&bytes, &movie, &[1, 2], None, &limits, |s| {
        if s.track == 1 {
            video.push((s.sample.decode_time, s.sample.sync, s.data[6]));
        } else {
            assert_eq!(s.data[1], sound as u8);
            sound += 1;
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(sound, 30);
    assert_eq!(video.len(), 15);
    for (i, &(time, sync, n)) in video.iter().enumerate() {
        assert_eq!((time, n), (i as u64 * 3600, i as u8));
        assert_eq!(sync, i == 0 || i == 10, "{i}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn stereo() -> AudioSetup {
    AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    }
}

fn h264() -> VideoSetup {
    VideoSetup {
        aspect: None,
        codec: VideoCodec::H264,
        size: [176, 144],
        colour: None,
    }
}

#[test]
fn audio_that_starts_after_the_video_waits_behind_an_empty_edit() {
    let dir =
        std::env::temp_dir().join(format!("pieria-transcode-mp4-late-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("late.mp4");
    let mut file: Box<dyn Output> = Box::new(Mp4File::create(&path).unwrap());
    file.set_streams(h264(), Some(stereo()));
    // The audio's first frame, priming and all, 50 ms (2,400 samples) after the first picture.
    let frames = audio_frames(2400, 10);
    let segment = Segment {
        number: 0,
        pictures: &pictures(0, 10),
        end_ns: 400 * MS,
        audio: &frames,
        ends: true,
    };
    file.write(&segment, &sets()).unwrap();
    file.finish().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let movie = pieria_mp4::read(&bytes, &Limits::default()).unwrap();
    let edits = &movie.tracks[1].edits;
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert_eq!(edits[0].media_time, None);
    // The sound itself starts 1,024 samples into the frame, 71.33 ms after the picture: 71 of
    // the movie's ticks of 1 ms, its priming skipped rather than played.
    assert_eq!(movie.timescale, 1000);
    assert_eq!(edits[0].duration, 71);
    assert_eq!(edits[1].media_time, Some(1024));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_movie_box_settles_where_offsets_cross_32_bits_one_track_after_another() {
    let dir =
        std::env::temp_dir().join(format!("pieria-transcode-mp4-moov-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.mp4");
    let mut file = Mp4File::create(&path).unwrap();
    file.set_streams(h264(), Some(stereo()));
    file.record = Some(sets().record(VideoCodec::H264).unwrap());
    file.first_ns = Some(0);
    file.first_audio = Some(-1024);
    for (track, count) in [(0, 3), (1, 5)] {
        let t = &mut file.tables[track];
        t.sizes = vec![10; count];
        t.durations = vec![1024; count];
        t.sync = vec![true; count];
        t.chunks = vec![(0, count as u32)];
    }
    let before = 40u64;
    let small = file.movie(0).unwrap().len() as u64;
    // The video's chunk crosses 32 bits once the box comes first; the audio's only once the
    // video's offsets have grown the box by 4 bytes.
    let edge = u64::from(u32::MAX) - before - small;
    file.tables[0].chunks = vec![(edge + 1, 3)];
    file.tables[1].chunks = vec![(edge - 2, 5)];
    let moov = crate::level::settle(2, before, |at| file.movie(at)).unwrap();
    // What's written is what the offsets were worked out for.
    let again = file.movie(before + moov.len() as u64).unwrap();
    assert_eq!(again, moov);
    assert_eq!(moov.len() as u64, small + 8);
    drop(file);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_run_that_stops_leaves_no_temporary_file() {
    let dir =
        std::env::temp_dir().join(format!("pieria-transcode-mp4-stop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stopped.mp4");
    let mut file: Box<dyn Output> = Box::new(Mp4File::create(&path).unwrap());
    file.set_streams(h264(), None);
    let segment = Segment {
        number: 0,
        pictures: &pictures(0, 5),
        end_ns: 200 * MS,
        audio: &[],
        ends: true,
    };
    file.write(&segment, &sets()).unwrap();
    assert!(dir.join("stopped.mp4.samples.part").exists());
    drop(file);
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn samples_move_up_in_place() {
    let dir = std::env::temp_dir().join(format!("pieria-transcode-shift-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shift");
    let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    // Chunks smaller than the move, so pieces overlap where they land.
    shift_up(&mut f, 1000, 37, 16).unwrap();
    drop(f);
    let moved = std::fs::read(&path).unwrap();
    assert_eq!(moved.len(), 1037);
    assert_eq!(&moved[37..], &data[..]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn audio_that_isnt_encoded_to_aac_here_has_no_priming_to_skip() {
    use crate::transcode::audio::Described;
    let track = |codec| pieria_fmp4::TrackSetup {
        id: 2,
        timescale: 48_000,
        language: Some(*b"fra"),
        entry: pieria_fmp4::SampleEntry::Audio {
            sample_rate: 48_000,
            channels: 2,
            sample_size: 16,
            codec,
        },
        extra: Vec::new(),
    };
    let private = [&b"fLaC\x80\0\0\x22"[..], &[0x10; 34]].concat();
    let flac = pieria_fmp4::AudioCodec::Flac {
        dfla: pieria_fmp4::setup::dfla(&private).unwrap(),
    };
    // (Its frames' first time, what's skipped.) A copied stream's own frames before the first
    // picture are skipped, a lossless one's all play.
    for (first, skipped) in [(0i64, 0), (-1024, 1024)] {
        let name = format!("pieria-transcode-mp4-flac-{}{first}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.mp4");
        let mut file: Box<dyn Output> = Box::new(Mp4File::create(&path).unwrap());
        let setup = AudioSetup {
            described: Some(std::sync::Arc::new(Described {
                carried: pieria_remux::Carried::Mp4(track(flac.clone())),
                clock: 48_000,
                aac: false,
            })),
            ..stereo()
        };
        file.set_streams(h264(), Some(setup));
        let mut frames = audio_frames(first, 4);
        for (k, f) in frames.iter_mut().enumerate() {
            f.samples = first + k as i64 * 4096;
            f.lasts = if k == 3 { 1000 } else { 4096 };
        }
        let segment = Segment {
            number: 0,
            pictures: &pictures(0, 10),
            end_ns: 400 * MS,
            audio: &frames,
            ends: true,
        };
        file.write(&segment, &sets()).unwrap();
        file.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let limits = Limits::default();
        let movie = pieria_mp4::read(&bytes, &limits).unwrap();
        assert_eq!(movie.tracks[1].edits[0].media_time, Some(skipped));
        let mut lasts = Vec::new();
        pieria_mp4::each_sample(&bytes, &movie, &[2], None, &limits, |s| {
            lasts.push(s.duration);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!(lasts, [4096, 4096, 4096, 1000]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
