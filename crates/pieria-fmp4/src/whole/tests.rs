use std::ops::ControlFlow;

use pieria_core::Limits;

use super::*;

/// Each track's chunks: video's, then audio's.
type Chunks = (Vec<(u64, u32)>, Vec<(u64, u32)>);
use crate::{AudioCodec, SampleEntry, VideoCodec};

fn video_setup() -> TrackSetup {
    TrackSetup {
        id: 1,
        timescale: 12_288,
        language: None,
        entry: SampleEntry::Video {
            width: 64,
            height: 48,
            codec: VideoCodec::Avc {
                config: vec![1, 0x42, 0, 0x0A, 0xFF, 0xE0, 0],
            },
        },
        extra: Vec::new(),
    }
}

fn audio_setup() -> TrackSetup {
    TrackSetup {
        id: 2,
        timescale: 48_000,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: 48_000,
            channels: 2,
            sample_size: 16,
            codec: AudioCodec::Alac {
                config: vec![0; 28],
            },
        },
        extra: Vec::new(),
    }
}

#[test]
fn a_whole_file_reads_back_as_written() {
    let (video, audio) = (video_setup(), audio_setup());
    // Video: 6 samples of 512 ticks, reordered (composition offsets), the first and fourth sync.
    let v_sizes = [10, 4, 5, 9, 3, 4];
    let v_durations = [512; 6];
    let v_comp = [1024, 2048, 512, 1024, 2048, 512];
    let v_sync = [true, false, false, true, false, false];
    let a_sizes = [7, 7, 7];
    let a_durations = [1024, 1024, 500];
    let ftyp_len = 32u64;
    // Chunks: video 0-2, audio 0-2, video 3-5, laid out after a movie box of a size worked out
    // by writing it once.
    let tracks = |at: u64| {
        let v1 = at;
        let a1 = v1 + 19;
        let v2 = a1 + 21;
        (vec![(v1, 3), (v2, 3)], vec![(a1, 3)])
    };
    let build = |chunks: &Chunks| {
        whole_movie(&[
            WholeTrack {
                setup: &video,
                sizes: &v_sizes,
                durations: &v_durations,
                composition: &v_comp,
                sync: &v_sync,
                chunks: &chunks.0,
                media_start: 1024,
                trim: 0,
                delay: 0,
                roll: None,
            },
            WholeTrack {
                setup: &audio,
                sizes: &a_sizes,
                durations: &a_durations,
                composition: &[],
                sync: &[],
                chunks: &chunks.1,
                media_start: 0,
                trim: 0,
                delay: 4800,
                roll: Some(-1),
            },
        ])
        .unwrap()
    };
    let first = build(&tracks(0));
    let data_at = ftyp_len + first.len() as u64 + 8;
    let moov = build(&tracks(data_at));
    assert_eq!(moov.len(), first.len());
    let mut file = vec![0u8; ftyp_len as usize];
    file[..8].copy_from_slice(b"\0\0\0\x20ftyp");
    file[8..12].copy_from_slice(b"isom");
    file.extend_from_slice(&moov);
    let payload: Vec<u8> = (0..59).map(|i| i as u8).collect();
    file.extend_from_slice(&(8 + payload.len() as u32).to_be_bytes());
    file.extend_from_slice(b"mdat");
    file.extend_from_slice(&payload);
    let movie = pieria_mp4::read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(movie.timescale, MOVIE_TIMESCALE);
    let v = &movie.tracks[0];
    let samples: Vec<_> = pieria_mp4::samples(&v.sample_tables)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let sizes: Vec<u32> = samples.iter().map(|s| s.size).collect();
    assert_eq!(sizes, v_sizes);
    let comp: Vec<i64> = samples
        .iter()
        .map(|s| s.presentation_time - s.decode_time as i64)
        .collect();
    assert_eq!(comp, v_comp.map(i64::from));
    let sync: Vec<bool> = samples.iter().map(|s| s.sync).collect();
    assert_eq!(sync, v_sync);
    assert_eq!(samples[3].offset, data_at + 19 + 21);
    assert_eq!(v.edits[0].media_time, Some(1024));
    // The edit shows every frame, 3,072 ticks (250 ms), from the first composition offset on:
    // that offset moves the frames, it cuts none.
    assert_eq!(v.edits[0].duration, 250);
    // The sound starts 0.1 s in, after an empty edit.
    let a = &movie.tracks[1];
    assert_eq!((a.edits[0].media_time, a.edits[0].duration), (None, 100));
    assert_eq!(a.edits[1].media_time, Some(0));
    // Every sample's bytes are where its offset says.
    let mut read = Vec::new();
    pieria_mp4::each_sample(
        file.as_slice(),
        &movie,
        &[1, 2],
        None,
        &Limits::default(),
        |s| {
            read.push((s.track, s.data.len()));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(read.len(), 9);
}

#[test]
fn an_empty_edit_rounds_to_the_nearest_movie_tick() {
    // 22,976 samples at 48 kHz are 478.667 ms: the empty edit lasts 479, not 478.
    let audio = audio_setup();
    let chunks = [(1000u64, 1u32)];
    let moov = whole_movie(&[WholeTrack {
        setup: &audio,
        sizes: &[7],
        durations: &[1024],
        composition: &[],
        sync: &[],
        chunks: &chunks,
        media_start: 0,
        trim: 0,
        delay: 22_976,
        roll: None,
    }])
    .unwrap();
    let mut file = b"\0\0\0\x10ftypisom\0\0\x02\0".to_vec();
    file.extend_from_slice(&moov);
    let movie = pieria_mp4::read(file.as_slice(), &Limits::default()).unwrap();
    let edit = &movie.tracks[0].edits[0];
    assert_eq!((edit.media_time, edit.duration), (None, 479));
}

#[test]
fn the_file_type_names_av01_for_an_av1_track_where_ffmpeg_does() {
    let mut av1 = video_setup();
    av1.entry = SampleEntry::Video {
        width: 64,
        height: 48,
        codec: VideoCodec::Av1 {
            config: vec![0x81, 0x00, 0x0C, 0x00],
        },
    };
    let track = |setup| WholeTrack {
        setup,
        sizes: &[],
        durations: &[],
        composition: &[],
        sync: &[],
        chunks: &[],
        media_start: 0,
        trim: 0,
        delay: 0,
        roll: None,
    };
    let audio = audio_setup();
    let ftyp = file_type(&[track(&av1), track(&audio)]);
    // ffmpeg 9.0.2's `-movflags +faststart` output for an AV1 track.
    assert_eq!(&ftyp[8..], b"isom\x00\x00\x02\x00isomav01iso2mp41");
    let avc = video_setup();
    let ftyp = file_type(&[track(&avc)]);
    assert_eq!(&ftyp[8..], b"isom\x00\x00\x02\x00isomiso2avc1mp41");
}
