use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_mp4::{Edit, FourCc};

use super::*;
use crate::testing::tracks;

/// A whole file of `tracks()`: 30 video samples of 533 ticks (a keyframe every 10) and 40 audio
/// samples of 1024, the first 1024 ticks priming, in chunks of five samples a track taking turns;
/// each sample's bytes its track's ID then its number.
fn file() -> Vec<u8> {
    let setups = tracks();
    let video_sizes: Vec<u32> = (0..30).map(|i| 100 + i * 7).collect();
    let audio_sizes: Vec<u32> = (0..40).map(|i| 50 + i % 3).collect();
    let mut data: Vec<u8> = Vec::new();
    let mut chunks: [Vec<(u64, u32)>; 2] = [Vec::new(), Vec::new()];
    let (mut v, mut a) = (0usize, 0usize);
    while v < 30 || a < 40 {
        for (track, sizes, next) in [(0usize, &video_sizes, &mut v), (1, &audio_sizes, &mut a)] {
            let take = (sizes.len() - *next).min(5);
            if take == 0 {
                continue;
            }
            chunks[track].push((data.len() as u64, take as u32));
            for (n, &size) in sizes.iter().enumerate().skip(*next).take(take) {
                let pair = [track as u8 + 1, n as u8];
                data.extend(std::iter::repeat_n(pair, size as usize / 2).flatten());
                if size % 2 == 1 {
                    data.push(track as u8 + 1);
                }
            }
            *next += take;
        }
    }
    let sync = [1, 11, 21];
    let video_durations = vec![533u32; 30];
    let audio_durations = vec![1024u32; 40];
    let movie = |data_at: u64| {
        let shifted: [Vec<(u64, u32)>; 2] = chunks
            .clone()
            .map(|c| c.iter().map(|&(at, n)| (at + data_at, n)).collect());
        whole_movie(&[
            WholeTrack {
                setup: &setups[0],
                sizes: &video_sizes,
                durations: &video_durations,
                sync: Some(&sync),
                chunks: &shifted[0],
                skip: 0,
                delay: 0,
                roll: None,
            },
            WholeTrack {
                setup: &setups[1],
                sizes: &audio_sizes,
                durations: &audio_durations,
                sync: None,
                chunks: &shifted[1],
                skip: 1024,
                delay: 0,
                roll: Some(-1),
            },
        ])
        .unwrap()
    };
    let ftyp = video_file_type(false);
    let size = movie(0).len();
    let moov = movie((ftyp.len() + size + 8) as u64);
    let mut out = ftyp;
    out.extend_from_slice(&moov);
    out.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(b"mdat");
    out.extend_from_slice(&data);
    out
}

#[test]
fn reads_back_with_every_sample_where_its_chunk_says() {
    let bytes = file();
    let limits = Limits::default();
    let movie = pieria_mp4::read(&bytes[..], &limits).unwrap();
    assert_eq!(movie.major_brand, Some(FourCc(*b"isom")));
    assert_eq!(
        movie.compatible_brands,
        [b"isom", b"iso2", b"mp41"].map(|b| FourCc(*b))
    );
    assert!(!movie.fragmented);
    // 48,000 is the smallest every track's time scale divides.
    assert_eq!(movie.timescale, 48_000);
    let [video, audio] = [&movie.tracks[0], &movie.tracks[1]];
    // Each lasts its edit in the movie's ticks; its media in its own.
    assert_eq!((video.timescale, video.media_duration), (16_000, 30 * 533));
    assert_eq!((video.duration, audio.duration), (30 * 533 * 3, 39 * 1024));
    assert_eq!(audio.media_duration, 40 * 1024);
    assert_eq!(movie.duration, 30 * 533 * 3);
    assert_eq!(
        audio.edits,
        [Edit {
            duration: 39 * 1024,
            media_time: Some(1024),
            rate: 0x10000
        }]
    );
    assert_eq!(video.edits[0].duration, 30 * 533 * 3);
    assert_eq!(video.edits[0].media_time, Some(0));
    let mut seen = [Vec::new(), Vec::new()];
    pieria_mp4::each_sample(&bytes[..], &movie, &[1, 2], None, &limits, |s| {
        let track = s.track as usize - 1;
        let n = seen[track].len();
        assert_eq!(s.data[0], s.track as u8, "track {track} sample {n}");
        assert_eq!(s.data[1], n as u8);
        seen[track].push((s.sample.decode_time, s.sample.sync));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(seen[0].len(), 30);
    assert_eq!(seen[1].len(), 40);
    for (i, &(time, sync)) in seen[0].iter().enumerate() {
        assert_eq!(time, i as u64 * 533);
        assert_eq!(sync, i % 10 == 0, "{i}");
    }
    assert!(seen[1].iter().all(|&(_, sync)| sync));
}

#[test]
fn durations_run_and_time_scales_meet() {
    assert_eq!(runs(&[5, 5, 5, 6, 5, 5]), [(3, 5), (1, 6), (2, 5)]);
    assert!(runs(&[]).is_empty());
    assert_eq!(movie_timescale([30_000, 44_100].into_iter()), 4_410_000);
    assert_eq!(movie_timescale([90_000, 48_000].into_iter()), 720_000);
    assert_eq!(movie_timescale([4_000_037, 4_000_039].into_iter()), 1000);
}

#[test]
fn tables_that_disagree_are_refused() {
    let setups = tracks();
    let track = WholeTrack {
        setup: &setups[0],
        sizes: &[1, 2, 3],
        durations: &[1, 1],
        sync: None,
        chunks: &[(0, 3)],
        skip: 0,
        delay: 0,
        roll: None,
    };
    assert!(whole_movie(&[track]).is_err());
    let short_chunks = WholeTrack {
        durations: &[1, 1, 1],
        chunks: &[(0, 2)],
        ..track
    };
    assert!(whole_movie(&[short_chunks]).is_err());
}

#[test]
fn h264_files_are_compatible_with_avc1() {
    let ftyp = video_file_type(true);
    assert_eq!(&ftyp[4..8], b"ftyp");
    assert_eq!(&ftyp[16..], b"isomiso2avc1mp41");
}

#[test]
fn a_track_that_starts_late_gets_an_empty_edit_first() {
    let setups = tracks();
    let sizes = [10u32, 10];
    let durations = [1024u32, 1024];
    let audio = WholeTrack {
        setup: &setups[1],
        sizes: &sizes,
        durations: &durations,
        sync: None,
        chunks: &[(0, 2)],
        skip: 0,
        // 50 ms at 48 kHz.
        delay: 2400,
        roll: None,
    };
    let moov = whole_movie(&[audio]).unwrap();
    let mut file = video_file_type(false);
    file.extend_from_slice(&moov);
    file.extend_from_slice(&28u32.to_be_bytes());
    file.extend_from_slice(b"mdat");
    file.extend_from_slice(&[0; 20]);
    let movie = pieria_mp4::read(&file[..], &Limits::default()).unwrap();
    let track = &movie.tracks[0];
    assert_eq!(
        track.edits,
        [
            Edit {
                duration: 2400,
                media_time: None,
                rate: 0x10000
            },
            Edit {
                duration: 2048,
                media_time: Some(0),
                rate: 0x10000
            }
        ]
    );
    // The track, and the movie, last as long as both edits.
    assert_eq!((track.duration, movie.duration), (4448, 4448));
}
