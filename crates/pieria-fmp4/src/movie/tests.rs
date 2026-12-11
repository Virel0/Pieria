use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_mp4::{Edit, FourCc};

use super::*;
use crate::{AudioCodec, SampleEntry};

/// A stereo ALAC track at 44.1 kHz, its setup made up: nothing here reads it.
fn track() -> TrackSetup {
    TrackSetup {
        id: 1,
        timescale: 44_100,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: 44_100,
            channels: 2,
            sample_size: 16,
            codec: AudioCodec::Alac {
                config: vec![0; 28],
            },
        },
        extra: Vec::new(),
    }
}

/// A whole file of `sizes` samples, each filled with its own number, its movie box first.
fn file(sizes: &[u32], tags: &[Tag]) -> Vec<u8> {
    let samples = Samples {
        sizes,
        frame_length: 4096,
        last_length: 1000,
        priming: 0,
        roll: None,
    };
    let data: Vec<u8> = sizes
        .iter()
        .enumerate()
        .flat_map(|(i, &n)| std::iter::repeat_n(i as u8, n as usize))
        .collect();
    let ftyp = audio_file_type();
    // The movie box's size doesn't depend on where the data starts while it fits 32 bits.
    let size = audio_movie(&track(), &samples, 0, tags).unwrap().len();
    let data_at = (ftyp.len() + size + 8) as u64;
    let moov = audio_movie(&track(), &samples, data_at, tags).unwrap();
    assert_eq!(moov.len(), size);
    let mut out = ftyp;
    out.extend_from_slice(&moov);
    out.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(b"mdat");
    out.extend_from_slice(&data);
    out
}

#[test]
fn reads_back_as_a_movie_whose_samples_are_found() {
    let sizes: Vec<u32> = (0..300).map(|i| 3000 + i * 37 % 5000).collect();
    let bytes = file(&sizes, &[]);
    let limits = Limits::default();
    let movie = pieria_mp4::read(&bytes[..], &limits).unwrap();
    assert_eq!(movie.major_brand, Some(FourCc(*b"M4A ")));
    assert_eq!(
        movie.compatible_brands,
        [b"M4A ", b"isom", b"iso2"].map(|b| FourCc(*b))
    );
    assert!(!movie.fragmented);
    let duration = 299 * 4096 + 1000;
    assert_eq!((movie.timescale, movie.duration), (44_100, duration));
    let track = &movie.tracks[0];
    assert_eq!((track.timescale, track.duration), (44_100, duration));
    assert_eq!(
        track.edits,
        [Edit {
            duration,
            media_time: Some(0),
            rate: 0x10000
        }]
    );
    let mut seen = 0;
    pieria_mp4::each_sample(&bytes[..], &movie, &[1], None, &limits, |s| {
        assert_eq!(s.data.len(), sizes[seen] as usize);
        assert!(s.data.iter().all(|&b| b == seen as u8));
        seen += 1;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(seen, 300);
}

#[test]
fn chunks_hold_a_mebibyte_at_most() {
    let sizes = [600_000, 400_000, 48_576, 1, 1_048_576, 2_000_000, 5];
    assert_eq!(
        chunks(&sizes, 100),
        [
            (100, 3),
            (1_048_676, 1),
            (1_048_677, 1),
            (2_097_253, 1),
            (4_097_253, 1)
        ]
    );
    assert!(chunks(&[], 0).is_empty());
}

#[test]
fn offsets_past_32_bits_take_64() {
    let samples = Samples {
        sizes: &[10, 10],
        frame_length: 4096,
        last_length: 4096,
        priming: 0,
        roll: None,
    };
    let narrow = audio_movie(&track(), &samples, u64::from(u32::MAX), &[]).unwrap();
    let wide = audio_movie(&track(), &samples, u64::from(u32::MAX) + 1, &[]).unwrap();
    let has = |b: &[u8], kind: &[u8]| b.windows(4).any(|w| w == kind);
    assert!(has(&narrow, b"stco") && !has(&narrow, b"co64"));
    assert!(has(&wide, b"co64") && !has(&wide, b"stco"));
    assert_eq!(wide.len(), narrow.len() + 4);
}

#[test]
fn tags_are_laid_out_as_ffmpeg_writes_them() {
    let tags = [
        Tag::Text(*b"\xA9nam", "Tone".into()),
        Tag::Flag(*b"cpil", true),
        Tag::Position(*b"trkn", 3, 12),
    ];
    let moov = audio_movie(
        &track(),
        &Samples {
            sizes: &[1],
            frame_length: 4096,
            last_length: 1,
            priming: 0,
            roll: None,
        },
        0,
        &tags,
    )
    .unwrap();
    let at = moov.windows(4).position(|w| w == b"udta").unwrap() - 4;
    // ffmpeg's `ipod` muxer's user data for these tags, box for box.
    let expected = [
        &b"\x00\x00\x00\x92udta\x00\x00\x00\x8ameta\x00\x00\x00\x00"[..],
        b"\x00\x00\x00\x21hdlr\x00\x00\x00\x00\x00\x00\x00\x00mdirappl\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        b"\x00\x00\x00\x5dilst",
        b"\x00\x00\x00\x1c\xA9nam\x00\x00\x00\x14data\x00\x00\x00\x01\x00\x00\x00\x00Tone",
        b"\x00\x00\x00\x19cpil\x00\x00\x00\x11data\x00\x00\x00\x15\x00\x00\x00\x00\x01",
        b"\x00\x00\x00\x20trkn\x00\x00\x00\x18data\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x03\x00\x0c\x00\x00",
    ]
    .concat();
    assert_eq!(&moov[at..], &expected[..]);
}

#[test]
fn refuses_a_track_it_cant_write() {
    let mut bad = track();
    bad.id = 0;
    let samples = Samples {
        sizes: &[],
        frame_length: 4096,
        last_length: 0,
        priming: 0,
        roll: None,
    };
    assert!(audio_movie(&bad, &samples, 0, &[]).is_err());
}

#[test]
fn an_encoders_priming_is_edited_out() {
    // ffmpeg's E-AC-3 in MP4: a second at 48 kHz after 256 samples of priming, the last frame
    // cut to make the media 48,256 samples long; the movie and the track last 48,000.
    let samples = Samples {
        sizes: &[100; 32],
        frame_length: 1536,
        last_length: 640,
        priming: 256,
        roll: None,
    };
    let mut t = track();
    t.timescale = 48_000;
    let moov = audio_movie(&t, &samples, 0, &[]).unwrap();
    let mut file = audio_file_type();
    file.extend_from_slice(&moov);
    file.extend_from_slice(&(3208u32).to_be_bytes());
    file.extend_from_slice(b"mdat");
    file.extend(std::iter::repeat_n(0u8, 3200));
    let movie = pieria_mp4::read(&file[..], &Limits::default()).unwrap();
    assert_eq!(movie.duration, 48_000);
    let track = &movie.tracks[0];
    assert_eq!((track.duration, track.media_duration), (48_000, 48_256));
    assert_eq!(
        track.edits,
        [Edit {
            duration: 48_000,
            media_time: Some(256),
            rate: 0x10000
        }]
    );
    // The edit list's bytes as ffmpeg wrote them.
    let at = moov.windows(4).position(|w| w == b"elst").unwrap() - 4;
    assert_eq!(
        &moov[at..at + 28],
        b"\x00\x00\x00\x1celst\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\xbb\x80\x00\x00\x01\x00\x00\x01\x00\x00"
    );
}

#[test]
fn a_roll_group_follows_the_chunk_offsets() {
    // ffmpeg's AAC in MP4: every sample in one roll group of -1, after the chunk offsets.
    let samples = Samples {
        sizes: &[100; 45],
        frame_length: 1024,
        last_length: 68,
        priming: 1024,
        roll: Some(-1),
    };
    let moov = audio_movie(&track(), &samples, 0, &[]).unwrap();
    let sgpd: &[u8] = b"\0\0\0\x1asgpd\x01\0\0\0roll\0\0\0\x02\0\0\0\x01\xff\xff";
    let sbgp: &[u8] = b"\0\0\0\x1csbgp\0\0\0\0roll\0\0\0\x01\0\0\0\x2d\0\0\0\x01";
    let mut groups = sgpd.to_vec();
    groups.extend_from_slice(sbgp);
    let stco = moov.windows(4).position(|w| w == b"stco").unwrap() - 4;
    let size = u32::from_be_bytes(moov[stco..stco + 4].try_into().unwrap()) as usize;
    assert_eq!(&moov[stco + size..stco + size + groups.len()], &groups[..]);
    // Without one, none.
    let plain = Samples {
        roll: None,
        ..samples
    };
    let moov = audio_movie(&track(), &plain, 0, &[]).unwrap();
    assert!(!moov.windows(4).any(|w| w == b"sgpd" || w == b"sbgp"));
}
