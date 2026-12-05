//! What the tests share: tracks to set up, and reading what was written back with
//! `pieria-mp4`.

use pieria_core::Limits;
use pieria_mp4::{FragmentSample, Movie};

use crate::{AudioCodec, ExtraBox, SampleEntry, TrackSetup, VideoCodec};

/// An HEVC track (ID 1, 16000 ticks a second) and an AAC one (ID 2, 48000), with made-up
/// configuration bodies: nothing here reads them.
pub(crate) fn tracks() -> Vec<TrackSetup> {
    vec![
        TrackSetup {
            id: 1,
            timescale: 16_000,
            language: None,
            entry: SampleEntry::Video {
                width: 64,
                height: 48,
                codec: VideoCodec::Hevc {
                    config: vec![1, 2, 3, 4],
                    dolby_vision: None,
                },
            },
            extra: vec![ExtraBox {
                kind: *b"pasp",
                body: vec![0, 0, 0, 1, 0, 0, 0, 1],
            }],
        },
        TrackSetup {
            id: 2,
            timescale: 48_000,
            language: Some(*b"fra"),
            entry: SampleEntry::Audio {
                sample_rate: 48_000,
                channels: 2,
                sample_size: 16,
                codec: AudioCodec::Mp4a {
                    esds: vec![0, 0, 0, 0, 3, 0],
                },
            },
            extra: Vec::new(),
        },
    ]
}

/// The movie and fragment samples `pieria-mp4` reads from `file`.
pub(crate) fn read_back(file: &[u8]) -> (Movie, Vec<FragmentSample>) {
    let limits = Limits::default();
    let movie = pieria_mp4::read(file, &limits).unwrap();
    let samples = pieria_mp4::fragments(file, &movie, &limits)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    (movie, samples)
}
