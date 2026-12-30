use pieria_mp4::{EntryKind, FourCc, Language};

use super::*;
use crate::testing::{read_back, tracks};
use crate::{AudioCodec, DolbyVision, VideoCodec};

#[test]
fn reads_back_as_a_fragmented_movie_with_its_tracks() {
    let (movie, samples) = read_back(&init_segment(&tracks()).unwrap());
    assert!(samples.is_empty());
    assert_eq!(movie.major_brand, Some(FourCc(*b"iso5")));
    assert_eq!(
        movie.compatible_brands,
        [b"iso5", b"iso6", b"mp41"].map(|b| FourCc(*b))
    );
    assert!(movie.fragmented);
    assert_eq!((movie.timescale, movie.duration), (1000, 0));
    let ids: Vec<_> = movie.fragment_defaults.iter().map(|d| d.track).collect();
    assert_eq!(ids, [1, 2]);
    assert!(
        movie
            .fragment_defaults
            .iter()
            .all(|d| (d.description, d.duration, d.size, d.flags) == (1, 0, 0, 0))
    );

    let [video, audio] = &movie.tracks[..] else {
        panic!("two tracks")
    };
    assert_eq!(
        (video.id, video.timescale, video.width, video.height),
        (1, 16_000, 64, 48)
    );
    assert!(video.enabled && video.in_movie && video.edits.is_empty());
    assert_eq!(video.handler, FourCc(*b"vide"));
    assert_eq!(video.handler_name.as_deref(), Some("VideoHandler"));
    assert_eq!(video.language, Language::Iso639("und".into()));
    assert_eq!(video.sample_tables.sizes.count(), 0);
    let entry = &video.entries[0];
    assert_eq!(entry.format, FourCc(*b"hvc1"));
    assert_eq!(
        entry.kind,
        EntryKind::Video {
            width: 64,
            height: 48,
            compressor: None,
            depth: 24
        }
    );
    assert_eq!(entry.atom(b"hvcC"), Some(&[1, 2, 3, 4][..]));
    assert_eq!(entry.atom(b"pasp"), Some(&[0, 0, 0, 1, 0, 0, 0, 1][..]));

    assert_eq!((audio.id, audio.timescale), (2, 48_000));
    assert_eq!(audio.handler, FourCc(*b"soun"));
    assert_eq!(audio.language, Language::Iso639("fra".into()));
    let entry = &audio.entries[0];
    assert_eq!(entry.format, FourCc(*b"mp4a"));
    assert_eq!(
        entry.kind,
        EntryKind::Audio {
            channels: 2,
            sample_size: 16,
            sample_rate: 48_000
        }
    );
    assert_eq!(entry.atom(b"esds"), Some(&[0, 0, 0, 0, 3, 0][..]));
}

#[test]
fn the_movie_header_names_the_next_free_track() {
    let mut setup = tracks();
    setup[0].id = 7;
    let init = init_segment(&setup).unwrap();
    let at = init.windows(4).position(|w| w == b"mvhd").unwrap();
    assert_eq!(init[at + 100..at + 104], 8u32.to_be_bytes());
}

#[test]
fn dolby_vision_makes_the_entry_dvh1_with_its_box_and_brand() {
    let mut setup = tracks();
    setup[0].entry = SampleEntry::Video {
        width: 128,
        height: 96,
        codec: VideoCodec::Hevc {
            config: vec![9],
            dolby_vision: Some(DolbyVision {
                kind: *b"dvvC",
                record: vec![1, 0, 0x10, 0x0D, 0x40],
            }),
        },
    };
    let (movie, _) = read_back(&init_segment(&setup).unwrap());
    assert_eq!(
        movie.compatible_brands,
        [b"iso5", b"iso6", b"dby1", b"mp41"].map(|b| FourCc(*b))
    );
    let entry = &movie.tracks[0].entries[0];
    assert_eq!(entry.format, FourCc(*b"dvh1"));
    let kinds: Vec<_> = entry.extra.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [b"hvcC", b"dvvC", b"pasp"].map(|b| FourCc(*b)));
    assert_eq!(entry.atom(b"dvvC"), Some(&[1, 0, 0x10, 0x0D, 0x40][..]));
}

#[test]
fn av1_gets_av01_with_its_record_and_the_av01_brand() {
    let mut setup = tracks();
    setup[0].entry = SampleEntry::Video {
        width: 64,
        height: 64,
        codec: VideoCodec::Av1 {
            config: vec![0x81, 0x00, 0x0C, 0x00],
        },
    };
    let (movie, _) = read_back(&init_segment(&setup).unwrap());
    // As ffmpeg 9.0.2 writes an AV1 track's init segment, and AV1's ISOBMFF binding asks.
    assert_eq!(
        movie.compatible_brands,
        [b"iso5", b"iso6", b"av01", b"mp41"].map(|b| FourCc(*b))
    );
    let entry = &movie.tracks[0].entries[0];
    assert_eq!(entry.format, FourCc(*b"av01"));
    let kinds: Vec<_> = entry.extra.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [b"av1C", b"pasp"].map(|b| FourCc(*b)));
    assert_eq!(entry.atom(b"av1C"), Some(&[0x81, 0x00, 0x0C, 0x00][..]));
}

#[test]
fn every_codec_gets_its_entry_and_box_and_dolbys_their_brand() {
    let audio = [
        (AudioCodec::Ac3 { dac3: vec![1] }, b"ac-3", b"dac3"),
        (AudioCodec::Eac3 { dec3: vec![2] }, b"ec-3", b"dec3"),
        (AudioCodec::Flac { dfla: vec![3] }, b"fLaC", b"dfLa"),
        (AudioCodec::Alac { config: vec![4] }, b"alac", b"alac"),
        (AudioCodec::Opus { dops: vec![5] }, b"Opus", b"dOps"),
        (AudioCodec::Mp4a { esds: vec![6] }, b"mp4a", b"esds"),
    ];
    for (codec, format, config) in audio {
        let mut setup = tracks();
        setup[1].entry = SampleEntry::Audio {
            sample_rate: 44_100,
            channels: 6,
            sample_size: 24,
            codec: codec.clone(),
        };
        let (movie, _) = read_back(&init_segment(&setup).unwrap());
        let dolby = movie.compatible_brands.contains(&FourCc(*b"dby1"));
        assert_eq!(dolby, matches!(format, b"ac-3" | b"ec-3"), "{format:?}");
        let entry = &movie.tracks[1].entries[0];
        assert_eq!(entry.format, FourCc(*format));
        assert_eq!(entry.extra.len(), 1);
        assert_eq!(entry.extra[0].kind, FourCc(*config));
        assert!(matches!(
            entry.kind,
            EntryKind::Audio {
                channels: 6,
                sample_size: 24,
                sample_rate: 44_100
            }
        ));
    }
    let mut setup = tracks();
    setup[0].entry = SampleEntry::Video {
        width: 1920,
        height: 1080,
        codec: VideoCodec::Avc { config: vec![1] },
    };
    let (movie, _) = read_back(&init_segment(&setup).unwrap());
    assert_eq!(movie.tracks[0].entries[0].format, FourCc(*b"avc1"));
    assert_eq!(movie.tracks[0].entries[0].atom(b"avcC"), Some(&[1][..]));
    assert_eq!(
        (movie.tracks[0].width, movie.tracks[0].height),
        (1920, 1080)
    );
}

#[test]
fn rates_past_16_bits_are_halved_in_the_entry_only() {
    for (rate, entry_rate) in [
        (65_535, 65_535),
        (88_200, 44_100),
        (96_000, 48_000),
        (192_000, 48_000),
        (176_400, 44_100),
        (u32::MAX, 65_535),
    ] {
        let mut setup = tracks();
        setup[1].timescale = rate;
        setup[1].entry = SampleEntry::Audio {
            sample_rate: rate,
            channels: 2,
            sample_size: 24,
            codec: AudioCodec::Flac { dfla: vec![0; 4] },
        };
        let (movie, _) = read_back(&init_segment(&setup).unwrap());
        assert_eq!(movie.tracks[1].timescale, rate);
        let EntryKind::Audio { sample_rate, .. } = movie.tracks[1].entries[0].kind else {
            panic!("an audio entry")
        };
        assert_eq!(sample_rate, entry_rate, "{rate}");
    }
}

#[test]
fn refuses_what_it_cant_write() {
    let refused = |change: fn(&mut Vec<TrackSetup>)| {
        let mut setup = tracks();
        change(&mut setup);
        init_segment(&setup).unwrap_err()
    };
    let invalid = |what| Error::Invalid { at: 0, what };
    assert_eq!(
        refused(Vec::clear),
        invalid("an init segment without tracks")
    );
    assert_eq!(refused(|t| t[0].id = 0), invalid("a track ID of 0"));
    assert_eq!(
        refused(|t| t[1].id = 1),
        invalid("two tracks with the same ID")
    );
    assert_eq!(
        refused(|t| t[0].timescale = 0),
        invalid("a track time scale of zero")
    );
    assert_eq!(
        refused(|t| t[1].language = Some(*b"FRA")),
        invalid("a language that isn't three lowercase letters")
    );
    assert_eq!(
        refused(|t| {
            t[0].entry = SampleEntry::Video {
                width: 1,
                height: 1,
                codec: VideoCodec::Hevc {
                    config: Vec::new(),
                    dolby_vision: Some(DolbyVision {
                        kind: *b"hvcC",
                        record: Vec::new(),
                    }),
                },
            }
        }),
        invalid("a Dolby Vision box other than dvcC, dvvC and dvwC")
    );
    assert_eq!(
        refused(|t| {
            if let SampleEntry::Audio { sample_rate, .. } = &mut t[1].entry {
                *sample_rate = 0;
            }
        }),
        invalid("an audio track with a sample rate of zero")
    );
}

#[test]
fn languages_pack_five_bits_a_letter() {
    assert_eq!(language(None), 0x55C4);
    assert_eq!(language(Some(*b"eng")), 0x15C7);
}

#[test]
fn each_track_is_shown_with_its_matrix() {
    let limits = pieria_core::Limits::default();
    let shown = |init: &[u8]| -> Vec<[i32; 9]> {
        let all = pieria_mp4::displayed(init, &limits).unwrap();
        all.iter().map(|m| m.values).collect()
    };
    let turned = pieria_mp4::turning(90.0, true);
    let init = init_segment_shown(&tracks(), &[turned]).unwrap();
    assert_eq!(shown(&init), [turned, MATRIX]);
    // Nothing else changes, and none is none turned.
    let plain = init_segment(&tracks()).unwrap();
    assert_eq!(shown(&plain), [MATRIX; 2]);
    assert_eq!(init.len(), plain.len());
    assert_eq!(init_segment_shown(&tracks(), &[]).unwrap(), plain);
}
