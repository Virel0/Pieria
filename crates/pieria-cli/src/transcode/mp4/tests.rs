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
    };
    let video = VideoSetup {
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
