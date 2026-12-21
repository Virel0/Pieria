use std::io::Cursor;
use std::ops::ControlFlow;

use super::*;
use crate::{
    Audio, BlockAddition, BlockMore, Chapter, ChapterTitle, Colour, Compression, Edition,
    Interlacing, Lace, Mastering, Projection, SimpleTag, Tag, TagValue, Video, each_frame, read,
    read_attachment, read_cues,
};

fn track(number: u64, kind: TrackKind, codec: &str) -> Track {
    Track {
        number,
        uid: Some(1000 + number),
        kind,
        codec_id: codec.to_owned(),
        codec_private: Vec::new(),
        name: None,
        language: "und".to_owned(),
        enabled: true,
        default: true,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        text_descriptions: None,
        original: None,
        commentary: None,
        default_duration_ns: None,
        codec_delay_ns: 0,
        seek_pre_roll_ns: 0,
        video: None,
        audio: None,
        compression: None,
        encrypted: false,
        chained_compression: false,
        max_block_addition_id: 0,
        block_additions: Vec::new(),
    }
}

/// A video track with every field the writer writes set, an audio track and a subtitle track.
fn tracks() -> Vec<Track> {
    let mut video = track(1, TrackKind::Video, "V_MPEGH/ISO/HEVC");
    video.codec_private = vec![1, 2, 3, 4];
    video.name = Some("Picture ✓".to_owned());
    video.language = "en-GB".to_owned();
    video.default_duration_ns = Some(41_708_333);
    video.video = Some(Video {
        pixel_width: 1920,
        pixel_height: 800,
        display_width: Some(1920),
        display_height: Some(1080),
        display_unit: 3,
        interlacing: Interlacing::Progressive,
        stereo_mode: 0,
        projection: None,
        colour: Some(Colour {
            matrix_coefficients: 9,
            bits_per_channel: 10,
            range: 1,
            transfer_characteristics: 16,
            primaries: 9,
            max_cll: Some(1000),
            max_fall: Some(400),
            chroma_subsampling_horz: None,
            chroma_subsampling_vert: None,
            cb_subsampling_horz: None,
            cb_subsampling_vert: None,
            chroma_siting_horz: 0,
            chroma_siting_vert: 0,
            mastering: None,
        }),
    });
    video.block_additions = vec![BlockAddition {
        value: Some(1),
        name: None,
        id_type: u64::from(u32::from_be_bytes(*b"dvcC")),
        extra_data: vec![1, 0, 16, 53],
    }];
    let mut audio = track(2, TrackKind::Audio, "A_OPUS");
    audio.language = "fra".to_owned();
    audio.default = false;
    audio.enabled = false;
    audio.original = Some(true);
    audio.commentary = Some(false);
    audio.codec_delay_ns = 6_500_000;
    audio.seek_pre_roll_ns = 80_000_000;
    audio.default_duration_ns = Some(20_000_000);
    audio.audio = Some(Audio {
        sampling_frequency: 48_000.0,
        output_sampling_frequency: Some(96_000.0),
        channels: 6,
        bit_depth: Some(24),
    });
    let mut subs = track(3, TrackKind::Subtitle, "S_TEXT/UTF8");
    subs.forced = true;
    subs.hearing_impaired = Some(true);
    vec![video, audio, subs]
}

fn chapters() -> Vec<Edition> {
    let title = |text: &str, language: &str| ChapterTitle {
        text: text.to_owned(),
        language: language.to_owned(),
    };
    vec![Edition {
        uid: Some(7),
        default: true,
        ordered: false,
        chapters: vec![Chapter {
            uid: 11,
            start_ns: 0,
            end_ns: Some(2_000_000_000),
            hidden: false,
            segment_uuid: None,
            titles: vec![title("Début", "fra"), title("Start", "en-US")],
            chapters: vec![Chapter {
                uid: 12,
                start_ns: 500_000_000,
                end_ns: None,
                hidden: true,
                segment_uuid: None,
                titles: vec![title("Inside", "eng")],
                chapters: Vec::new(),
            }],
        }],
    }]
}

fn tags() -> Vec<Tag> {
    let simple = |name: &str, value: TagValue| SimpleTag {
        name: name.to_owned(),
        language: "und".to_owned(),
        older_language: None,
        default: true,
        default_flag: None,
        value,
        children: Vec::new(),
    };
    let mut nested = simple("ACTOR", TagValue::String("Alice".to_owned()));
    nested.children = vec![simple("CHARACTER", TagValue::String("Bob".to_owned()))];
    nested.language = "de-AT".to_owned();
    nested.default = false;
    nested.default_flag = Some(false);
    vec![
        Tag {
            target_type_value: 50,
            target_type: None,
            track_uids: Vec::new(),
            edition_uids: Vec::new(),
            chapter_uids: Vec::new(),
            attachment_uids: Vec::new(),
            simple_tags: vec![
                simple("TITLE", TagValue::String("A film".to_owned())),
                nested,
            ],
        },
        Tag {
            target_type_value: 30,
            target_type: None,
            track_uids: vec![1002],
            edition_uids: vec![7],
            chapter_uids: vec![11],
            attachment_uids: vec![99],
            simple_tags: vec![
                simple("BLOB", TagValue::Binary(vec![0, 1, 2])),
                simple("EMPTY", TagValue::None),
            ],
        },
    ]
}

fn frame(track: u64, timestamp: i64, keyframe: bool, data: &[u8]) -> Frame {
    Frame {
        track,
        timestamp,
        keyframe,
        duration: None,
        lace: Lace { index: 0, count: 1 },
        discard_padding: None,
        additions: Vec::new(),
        data: data.to_vec(),
    }
}

/// Frames of every kind the writer has a rule for: keyframes and not, laced audio with
/// sizes alike and not, BlockGroups for durations, discard padding and a reference.
fn frames() -> Vec<Frame> {
    let laced = |timestamp: i64, sizes: &[usize]| {
        let count = u16::try_from(sizes.len()).unwrap();
        sizes
            .iter()
            .enumerate()
            .map(|(i, &size)| Frame {
                lace: Lace {
                    index: u16::try_from(i).unwrap(),
                    count,
                },
                ..frame(2, timestamp, true, &vec![u8::try_from(i).unwrap(); size])
            })
            .collect::<Vec<_>>()
    };
    let mut out = vec![
        frame(1, 0, true, b"key"),
        frame(2, -7, true, b"early"),
        frame(1, 125, false, b"delta"),
    ];
    out.extend(laced(20, &[3, 3, 3]));
    out.extend(laced(80, &[1, 400, 2, 70_000]));
    out.push(Frame {
        duration: Some(500),
        ..frame(3, 40, true, b"Hello")
    });
    out.push(Frame {
        duration: Some(42),
        ..frame(1, 83, false, b"delta with a duration")
    });
    out.push(frame(1, 1000, true, b"second key"));
    out.push(Frame {
        discard_padding: Some(-1_000_000),
        ..frame(2, 1001, true, b"padded at the start")
    });
    out.push(Frame {
        discard_padding: Some(3_250_000),
        duration: Some(18),
        ..frame(2, 1021, true, b"padded at the end")
    });
    out
}

fn write(contents: &Contents<'_>, attach: &[AttachedFile<'_>], frames: Vec<Frame>) -> Vec<u8> {
    let mut w = Writer::new(Cursor::new(Vec::new()), contents, &Limits::default()).unwrap();
    for a in attach {
        w.attach(a).unwrap();
    }
    for f in frames {
        w.frame(f).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn all_frames(data: &[u8]) -> Vec<Frame> {
    let mkv = read(data, &Limits::default()).unwrap();
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    let mut out = Vec::new();
    each_frame(data, &mkv, &numbers, None, &Limits::default(), |f| {
        out.push(f);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn what_is_written_reads_back_the_same() {
    let (tracks, chapters, tags) = (tracks(), chapters(), tags());
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: Some("A film ✓"),
        date_utc_ns: Some(-86_400_000_000_000),
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &chapters,
        tags: &tags,
    };
    let font = AttachedFile {
        uid: 99,
        name: "Font ✓.ttf",
        media_type: "font/ttf",
        description: Some("A font"),
        data: &[7; 3000],
    };
    let notes = AttachedFile {
        uid: 100,
        name: "notes.txt",
        media_type: "text/plain",
        description: None,
        data: b"",
    };
    let data = write(&contents, &[font, notes], frames());
    let mkv = read(&data[..], &Limits::default()).unwrap();
    assert_eq!(mkv.doc_type, crate::DocType::Matroska);
    assert_eq!(mkv.doc_type_version, 4);
    assert_eq!(mkv.title.as_deref(), Some("A film ✓"));
    assert_eq!(mkv.date_utc_ns, Some(-86_400_000_000_000));
    assert_eq!(mkv.info.timestamp_scale, 1_000_000);
    assert_eq!(mkv.tracks, tracks);
    assert_eq!(mkv.chapters, chapters);
    assert_eq!(mkv.tags, tags);
    let files: Vec<_> = mkv
        .attachments
        .iter()
        .map(|a| {
            let bytes = read_attachment(&data[..], a, &Limits::default()).unwrap();
            (
                a.uid,
                a.name.as_str(),
                a.media_type.as_str(),
                a.description.clone(),
                bytes,
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (
                99,
                "Font ✓.ttf",
                "font/ttf",
                Some("A font".to_owned()),
                vec![7; 3000]
            ),
            (100, "notes.txt", "text/plain", None, Vec::new()),
        ]
    );
    assert_eq!(all_frames(&data), frames());
}

#[test]
fn the_duration_is_where_the_last_frame_ends() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mkv_of = |frames| read(&write(&contents, &[], frames)[..], &Limits::default()).unwrap();
    // The video's last frame lasts the track's default duration (1000 + 41.708333 ms), past
    // the audio's last block, which lasts its BlockDuration (1021 + 18 ms).
    assert_eq!(mkv_of(frames()).info.duration_ns, Some(1_041_708_333));
    // A video frame without one lasts the track's default duration.
    let mkv = mkv_of(vec![frame(1, 2000, true, b"k")]);
    assert_eq!(mkv.info.duration_ns, Some(2_041_708_333));
    assert_eq!(mkv.title, None);
    assert!(mkv.chapters.is_empty() && mkv.tags.is_empty() && mkv.attachments.is_empty());
    // No frames, no duration.
    assert_eq!(mkv_of(Vec::new()).info.duration_ns, None);
    // A frame with no duration of its own or its track's lasts as long as the gap before it.
    let subtitles = |times: &[i64]| times.iter().map(|&t| frame(3, t, true, b"s")).collect();
    assert_eq!(
        mkv_of(subtitles(&[0, 32, 64])).info.duration_ns,
        Some(96_000_000)
    );
    assert_eq!(
        mkv_of(subtitles(&[100])).info.duration_ns,
        Some(100_000_000)
    );
    // A duration given beforehand is the one written.
    let given = Contents {
        duration_ns: Some(1_234_567_000),
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        ..contents
    };
    let data = write(&given, &[], frames());
    let mkv = read(&data[..], &Limits::default()).unwrap();
    assert_eq!(mkv.info.duration_ns, Some(1_234_567_000));
}

/// The clusters' timestamps, in the file's order, found by walking the blocks' headers.
fn cluster_times(data: &[u8]) -> Vec<u64> {
    let mut times = Vec::new();
    let mut at = 0;
    while let Some(i) = data[at..]
        .windows(4)
        .position(|w| w == [0x1F, 0x43, 0xB6, 0x75])
    {
        let cluster = at + i;
        // Four ID bytes, eight size bytes, then the Timestamp element: E7, its size, its value.
        assert_eq!(data[cluster + 12], 0xE7);
        let len = usize::from(data[cluster + 13] & 0x7F);
        let value = &data[cluster + 14..cluster + 14 + len];
        times.push(value.iter().fold(0, |v, b| (v << 8) | u64::from(*b)));
        at = cluster + 4;
    }
    times
}

#[test]
fn a_cluster_starts_at_each_video_keyframe_and_every_five_seconds() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    // Audio stored before the first keyframe shares its cluster.
    let mut frames = vec![frame(2, 0, true, b"a"), frame(1, 0, true, b"k")];
    // A long group of pictures: video and audio, a frame a second, no keyframe for 12 s.
    for s in 1..12 {
        frames.push(frame(1, s * 1000, false, b"d"));
        frames.push(frame(2, s * 1000, true, b"a"));
    }
    frames.push(frame(2, 12_000, true, b"a"));
    frames.push(frame(1, 12_040, true, b"k"));
    let data = write(&contents, &[], frames.clone());
    assert_eq!(cluster_times(&data), [0, 5000, 10_000, 12_040]);
    assert_eq!(all_frames(&data), frames);
    // Video keyframes are cued, and audio in the clusters without one.
    let mkv = read(&data[..], &Limits::default()).unwrap();
    let cues = read_cues(&data[..], &mkv, &Limits::default()).unwrap();
    let cued: Vec<_> = cues.iter().map(|c| (c.time, c.track)).collect();
    assert_eq!(cued, [(0, 1), (5000, 2), (10_000, 2), (12_040, 1)]);
}

#[test]
fn cues_point_at_their_blocks() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let data = write(&contents, &[], frames());
    let mkv = read(&data[..], &Limits::default()).unwrap();
    let cues = read_cues(&data[..], &mkv, &Limits::default()).unwrap();
    let cued: Vec<_> = cues.iter().map(|c| (c.time, c.track)).collect();
    // The video keyframes and the subtitle, in time order.
    assert_eq!(cued, [(0, 1), (40, 3), (1000, 1)]);
    for cue in &cues {
        // Each cue's cluster and relative position lead to a block of its track at its time.
        let first = all_from(&data, cue.cluster_at, cue.track);
        assert_eq!(first.timestamp, i64::try_from(cue.time).unwrap());
        let cluster_data = usize::try_from(cue.cluster_at).unwrap() + 12;
        let block = cluster_data + usize::try_from(cue.relative_position.unwrap()).unwrap();
        assert!(matches!(data[block], 0xA3 | 0xA0), "a block at {block}");
    }
}

fn all_from(data: &[u8], cluster_at: u64, track: u64) -> Frame {
    let mkv = read(data, &Limits::default()).unwrap();
    let mut found = None;
    each_frame(
        data,
        &mkv,
        &[track],
        Some(cluster_at),
        &Limits::default(),
        |f| {
            found = Some(f);
            Ok(ControlFlow::Break(()))
        },
    )
    .unwrap();
    found.unwrap()
}

#[test]
fn without_video_an_audio_track_is_cued_once_a_cluster() {
    let tracks = vec![tracks().remove(1)];
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let frames: Vec<_> = (0..300).map(|i| frame(2, i * 40, true, b"a")).collect();
    let data = write(&contents, &[], frames.clone());
    assert_eq!(cluster_times(&data), [0, 5000, 10_000]);
    let mkv = read(&data[..], &Limits::default()).unwrap();
    let cues = read_cues(&data[..], &mkv, &Limits::default()).unwrap();
    let cued: Vec<_> = cues.iter().map(|c| c.time).collect();
    assert_eq!(cued, [0, 5000, 10_000]);
    assert_eq!(all_frames(&data), frames);
}

#[test]
fn a_fine_tick_starts_a_cluster_before_a_block_time_overflows() {
    // Microsecond ticks: a block can be at most 32,767 ticks after its cluster's start.
    let tracks = vec![tracks().remove(1)];
    let contents = Contents {
        timestamp_scale: 1000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let frames: Vec<_> = (0..5).map(|i| frame(2, i * 20_000, true, b"a")).collect();
    let data = write(&contents, &[], frames.clone());
    assert_eq!(cluster_times(&data), [0, 40_000, 80_000]);
    assert_eq!(all_frames(&data), frames);
    assert_eq!(
        read(&data[..], &Limits::default())
            .unwrap()
            .info
            .timestamp_scale,
        1000
    );
}

#[test]
fn the_same_frames_give_the_same_bytes() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: Some("t"),
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    assert_eq!(
        write(&contents, &[], frames()),
        write(&contents, &[], frames())
    );
}

#[test]
fn a_file_cut_short_reads_up_to_its_last_block() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mut w = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    let frames = vec![
        frame(1, 0, true, b"key"),
        frame(1, 40, false, b"delta"),
        frame(1, 1000, true, b"key"),
    ];
    for f in frames.clone() {
        w.frame(f).unwrap();
    }
    // Flushed but never finished: the segment's and the last cluster's sizes stay unknown.
    w.out.file.flush().unwrap();
    let data = w.out.file.get_ref().get_ref().clone();
    assert_eq!(all_frames(&data), frames);
}

/// What describes a file of `tracks` alone, in milliseconds.
fn plain(tracks: &[Track]) -> Contents<'_> {
    Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks,
        chapters: &[],
        tags: &[],
    }
}

#[test]
fn refuses_what_it_cant_write() {
    let tracks = tracks();
    let contents = plain(&tracks);
    let limits = Limits::default();
    let new = || Writer::new(Cursor::new(Vec::new()), &contents, &limits).unwrap();
    let refused = |r: Result<(), WriteError>| matches!(r, Err(WriteError::Input(_)));

    assert!(
        refused(new().frame(frame(9, 0, true, b"x"))),
        "an unknown track"
    );
    let second = Frame {
        lace: Lace { index: 1, count: 2 },
        ..frame(2, 0, true, b"x")
    };
    assert!(
        refused(new().frame(second.clone())),
        "a lace's second frame first"
    );
    let mut w = new();
    w.frame(Frame {
        lace: Lace { index: 0, count: 2 },
        ..frame(2, 0, true, b"x")
    })
    .unwrap();
    assert!(
        refused(w.frame(frame(1, 0, true, b"x"))),
        "another frame inside a lace"
    );
    let mut w = new();
    w.frame(Frame {
        lace: Lace { index: 0, count: 2 },
        ..frame(2, 0, true, b"x")
    })
    .unwrap();
    assert!(
        matches!(w.finish(), Err(WriteError::Input(_))),
        "a lace cut short"
    );
    let mut w = new();
    w.frame(frame(1, 0, true, b"x")).unwrap();
    let late = AttachedFile {
        uid: 1,
        name: "a",
        media_type: "text/plain",
        description: None,
        data: b"",
    };
    assert!(refused(w.attach(&late)), "an attachment after a frame");
    assert!(
        refused(new().attach(&AttachedFile { uid: 0, ..late })),
        "a zero ID"
    );
    let bad_type = AttachedFile {
        media_type: "text/plain\n",
        ..late
    };
    assert!(
        refused(new().attach(&bad_type)),
        "a media type outside ASCII"
    );
    assert!(
        refused(new().frame(frame(1, -40_000, true, b"x"))),
        "a block long before zero"
    );

    let mut compressed = tracks.clone();
    compressed[2].compression = Some(Compression {
        algorithm: 0,
        settings: Vec::new(),
        scope: 1,
    });
    let mut encrypted = tracks.clone();
    encrypted[0].encrypted = true;
    let mut doubled = tracks.clone();
    doubled[1].number = 1;
    let mut bad_codec = tracks.clone();
    bad_codec[0].codec_id = "V_ÜBER".to_owned();
    for (what, tracks, scale) in [
        ("compressed", &compressed, 1_000_000),
        ("encrypted", &encrypted, 1_000_000),
        ("one number twice", &doubled, 1_000_000),
        ("a codec ID outside ASCII", &bad_codec, 1_000_000),
        ("a zero tick", &tracks, 0),
    ] {
        let contents = Contents {
            timestamp_scale: scale,
            tracks,
            ..contents
        };
        let made = Writer::new(Cursor::new(Vec::new()), &contents, &limits);
        assert!(matches!(made, Err(WriteError::Input(_))), "{what}");
    }
}

#[test]
fn output_failures_are_reported_as_such() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::StorageFull.into())
        }
    }
    impl Seek for Full {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(0)
        }
    }
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let w = Writer::new(Full, &contents, &Limits::default()).unwrap();
    assert_eq!(
        w.finish().err(),
        Some(WriteError::Output(io::ErrorKind::StorageFull))
    );
}

/// An output that records every write, so the file can be rebuilt as it stood at any moment.
#[derive(Default)]
struct Recorder {
    pos: u64,
    writes: Vec<(u64, Vec<u8>)>,
}

impl Write for Recorder {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes.push((self.pos, bytes.to_vec()));
        self.pos += bytes.len() as u64;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Recorder {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(at) => at,
            SeekFrom::Current(0) => self.pos,
            other => panic!("the writer doesn't seek {other:?}"),
        };
        Ok(self.pos)
    }
}

/// Every state the file passes through while written, each a cut at one more byte: writes that
/// add to the end are cut at every byte, while those that fill in what's written (sizes, the
/// seek head) land whole, as a few bytes within a page do.
fn states(writes: &[(u64, Vec<u8>)]) -> Vec<Vec<u8>> {
    let mut file: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    for (at, bytes) in writes {
        let at = usize::try_from(*at).unwrap();
        if at == file.len() {
            for k in 1..=bytes.len() {
                out.push([&file[..], &bytes[..k]].concat());
            }
            file.extend_from_slice(bytes);
        } else {
            file[at..at + bytes.len()].copy_from_slice(bytes);
            out.push(file.clone());
        }
    }
    out
}

#[test]
fn a_file_cut_anywhere_after_its_header_still_reads() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let limits = Limits::default();
    let files: Vec<(u64, Vec<u8>)> = vec![(1, vec![1; 300]), (2, vec![2; 200])];
    let frames: Vec<Frame> = frames()
        .into_iter()
        .map(|f| Frame {
            data: f.data[..f.data.len().min(50)].to_vec(),
            ..f
        })
        .collect();
    let mut w = Writer::new(Recorder::default(), &contents, &limits).unwrap();
    let header = usize::try_from(w.out.at).unwrap();
    for (uid, data) in &files {
        let file = AttachedFile {
            uid: *uid,
            name: "f",
            media_type: "font/ttf",
            description: None,
            data,
        };
        w.attach(&file).unwrap();
    }
    for f in frames.clone() {
        w.frame(f).unwrap();
    }
    let recorded = w.finish().unwrap();
    let mut checked = 0;
    for state in states(&recorded.writes) {
        if state.len() < header {
            continue;
        }
        let mkv =
            read(&state[..], &limits).unwrap_or_else(|e| panic!("{} bytes: {e}", state.len()));
        assert_eq!(mkv.tracks, tracks);
        for (a, (uid, data)) in mkv.attachments.iter().zip(&files) {
            assert_eq!(a.uid, *uid);
            assert_eq!(&read_attachment(&state[..], a, &limits).unwrap(), data);
        }
        let numbers: Vec<u64> = tracks.iter().map(|t| t.number).collect();
        let mut got = Vec::new();
        let _ = each_frame(&state[..], &mkv, &numbers, None, &limits, |f| {
            got.push(f);
            Ok(ControlFlow::Continue(()))
        });
        assert_eq!(got[..], frames[..got.len()], "{} bytes", state.len());
        checked += 1;
    }
    assert!(checked > 900, "{checked}");
}

#[test]
fn every_track_gets_a_uid_of_its_own_and_tags_keep_theirs() {
    // Track 1 has UID 2; track 2 has none, so its number is taken; track 3 repeats track 1's.
    let mut tracks = tracks();
    tracks[0].uid = Some(2);
    tracks[1].uid = None;
    tracks[2].uid = Some(2);
    let tag = Tag {
        target_type_value: 30,
        target_type: None,
        track_uids: vec![2],
        edition_uids: Vec::new(),
        chapter_uids: Vec::new(),
        attachment_uids: Vec::new(),
        simple_tags: vec![SimpleTag {
            name: "TITLE".to_owned(),
            language: "und".to_owned(),
            older_language: None,
            default: true,
            default_flag: None,
            value: TagValue::String("Picture".to_owned()),
            children: Vec::new(),
        }],
    };
    let tags = [tag];
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &tags,
    };
    let mkv = read(&write(&contents, &[], Vec::new())[..], &Limits::default()).unwrap();
    let uids: Vec<_> = mkv.tracks.iter().map(|t| t.uid).collect();
    assert_eq!(uids, [Some(2), Some(3), Some(4)]);
    // The tag still names track 1, the one that had UID 2.
    assert_eq!(mkv.tags[0].track_uids, [2]);
    assert_eq!(mkv.tracks[0].number, 1);
    assert_eq!(
        super::track_uids(&[track(5, TrackKind::Audio, "A_AAC")]),
        [1005]
    );
    let mut none = track(5, TrackKind::Audio, "A_AAC");
    none.uid = Some(0);
    assert_eq!(super::track_uids(&[none]), [5]);
}

#[test]
fn audio_is_cued_in_clusters_without_a_video_keyframe() {
    // A song with a cover picture: one video frame at the start, then only audio.
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mut frames = vec![frame(1, 0, true, b"cover")];
    frames.extend((0..300).map(|i| frame(2, i * 40, true, b"a")));
    let data = write(&contents, &[], frames);
    assert_eq!(cluster_times(&data), [0, 5000, 10_000]);
    let mkv = read(&data[..], &Limits::default()).unwrap();
    let cues = read_cues(&data[..], &mkv, &Limits::default()).unwrap();
    let cued: Vec<_> = cues.iter().map(|c| (c.time, c.track)).collect();
    assert_eq!(cued, [(0, 1), (5000, 2), (10_000, 2)]);
}

#[test]
fn a_block_group_that_isnt_a_keyframe_references_a_real_block_or_none_known() {
    let tracks = tracks();
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let with_duration = |timestamp, keyframe| Frame {
        duration: Some(40),
        ..frame(1, timestamp, keyframe, b"v")
    };
    let references = |frames: Vec<Frame>| -> Vec<Vec<u8>> {
        let data = write(&contents, &[], frames.clone());
        assert_eq!(all_frames(&data), frames);
        data.windows(3)
            .filter(|w| w[0] == 0xFB && w[1] & 0x80 != 0)
            .map(|w| w.to_vec())
            .collect()
    };
    // The first block of its track, and one at the same time as the block before: 0, "not
    // decodable alone, reference unknown".
    assert_eq!(
        references(vec![with_duration(0, false)]),
        [[0xFB, 0x81, 0x00]]
    );
    let same = vec![frame(1, 0, true, b"k"), with_duration(0, false)];
    assert_eq!(references(same), [[0xFB, 0x81, 0x00]]);
    // Otherwise the block before, 40 ticks back.
    let after = vec![frame(1, 0, true, b"k"), with_duration(40, false)];
    assert_eq!(references(after), [[0xFB, 0x81, 0xD8]]);
}

#[test]
fn a_colour_leaves_out_its_default_code_points() {
    let mut tracks = vec![tracks().remove(0)];
    let unspecified = Colour {
        matrix_coefficients: 2,
        bits_per_channel: 0,
        range: 0,
        transfer_characteristics: 2,
        primaries: 2,
        max_cll: None,
        max_fall: None,
        chroma_subsampling_horz: None,
        chroma_subsampling_vert: None,
        cb_subsampling_horz: None,
        cb_subsampling_vert: None,
        chroma_siting_horz: 0,
        chroma_siting_vert: 0,
        mastering: None,
    };
    tracks[0].video.as_mut().unwrap().colour = Some(unspecified);
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let data = write(&contents, &[], Vec::new());
    // An empty Colour element: its ID and a size of zero.
    assert!(data.windows(3).any(|w| w == [0x55, 0xB0, 0x80]));
    let mkv = read(&data[..], &Limits::default()).unwrap();
    assert_eq!(mkv.tracks, tracks);
}

#[test]
fn the_older_language_element_holds_only_an_iso_639_2_code() {
    let older = |tag: &str| -> String {
        let mut tracks = vec![tracks().remove(2)];
        tracks[0].language = tag.to_owned();
        let contents = Contents {
            timestamp_scale: 1_000_000,
            title: None,
            date_utc_ns: None,
            duration_ns: None,
            segment_uuid: None,
            prev_uuid: None,
            next_uuid: None,
            tracks: &tracks,
            chapters: &[],
            tags: &[],
        };
        let data = write(&contents, &[], Vec::new());
        let mkv = read(&data[..], &Limits::default()).unwrap();
        assert_eq!(mkv.tracks[0].language, tag);
        // The Language element (22 B5 9C) and its three letters.
        let at = data
            .windows(3)
            .position(|w| w == [0x22, 0xB5, 0x9C])
            .unwrap();
        assert_eq!(data[at + 3], 0x83, "{tag}");
        String::from_utf8(data[at + 4..at + 7].to_vec()).unwrap()
    };
    assert_eq!(older("fra"), "fra");
    assert_eq!(older("en-US"), "eng");
    assert_eq!(older("en"), "eng");
    assert_eq!(older("fr"), "fre");
    assert_eq!(older("zh-Hant"), "chi");
    assert_eq!(older("yue-HK"), "yue");
    assert_eq!(older("xx"), "und");
    assert_eq!(older("x-private"), "und");
}

#[test]
fn hdr_stereo_projection_links_and_block_additions_read_back_the_same() {
    let mut tracks = tracks();
    tracks[0].max_block_addition_id = 4;
    tracks[0].block_additions.push(BlockAddition {
        value: Some(4),
        name: Some("ITU-T T.35".to_owned()),
        id_type: 4,
        extra_data: Vec::new(),
    });
    let video = tracks[0].video.as_mut().unwrap();
    video.stereo_mode = 1;
    video.projection = Some(Projection {
        kind: 1,
        private: vec![0, 0, 0, 0, 1, 2, 3, 4],
        yaw: -0.0,
        pitch: 12.5,
        roll: 90.0,
    });
    let colour = video.colour.as_mut().unwrap();
    colour.chroma_subsampling_horz = Some(1);
    colour.chroma_subsampling_vert = Some(1);
    colour.cb_subsampling_horz = Some(0);
    colour.cb_subsampling_vert = Some(0);
    colour.chroma_siting_horz = 1;
    colour.chroma_siting_vert = 2;
    colour.mastering = Some(Mastering {
        red_x: Some(0.68),
        red_y: Some(0.32),
        green_x: Some(0.265),
        green_y: Some(0.69),
        blue_x: Some(0.15),
        blue_y: Some(0.06),
        white_x: Some(0.3127),
        white_y: Some(0.329),
        luminance_max: Some(1000.0),
        luminance_min: None,
    });
    let mut chapters = chapters();
    chapters[0].chapters[0].chapters[0].segment_uuid = Some([0xC4; 16]);
    let mut tags = tags();
    tags[1].target_type = Some("CHAPTER".to_owned());
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: Some([1; 16]),
        prev_uuid: Some([2; 16]),
        next_uuid: None,
        tracks: &tracks,
        chapters: &chapters,
        tags: &tags,
    };
    let more = |id: u64, data: &[u8]| BlockMore {
        id,
        data: data.to_vec(),
    };
    let mut frames = vec![
        Frame {
            additions: vec![more(1, b"alpha"), more(4, &[0xB5, 0, 0x3C])],
            ..frame(1, 0, true, b"key")
        },
        Frame {
            additions: vec![more(4, b"")],
            ..frame(1, 40, false, b"delta")
        },
    ];
    // A lace carries its block's additions on its first frame.
    frames.extend((0..3).map(|i| Frame {
        lace: Lace { index: i, count: 3 },
        additions: if i == 0 {
            vec![more(9, b"x")]
        } else {
            Vec::new()
        },
        ..frame(2, 50, true, b"same")
    }));
    let data = write(&contents, &[], frames.clone());
    let mkv = read(&data[..], &Limits::default()).unwrap();
    // Track 2 gives no MaxBlockAdditionID: its lace's addition with ID 9 raises it.
    let mut raised = tracks.clone();
    raised[1].max_block_addition_id = 9;
    assert_eq!(mkv.tracks, raised);
    assert_eq!(mkv.chapters, chapters);
    assert_eq!(mkv.tags, tags);
    assert_eq!(
        (mkv.segment_uuid, mkv.prev_uuid, mkv.next_uuid),
        (Some([1; 16]), Some([2; 16]), None)
    );
    assert_eq!(all_frames(&data), frames);
    // A BlockAddID of 1, the default, is written all the same.
    let alpha = [&[0xA6, 0x8A, 0xEE, 0x81, 0x01, 0xA5, 0x85][..], b"alpha"].concat();
    assert!(data.windows(alpha.len()).any(|w| w == alpha));
}

#[test]
fn a_copy_without_links_or_hdr_metadata_writes_none() {
    let tracks = tracks();
    let contents = plain(&tracks);
    let data = write(&contents, &[], vec![frame(1, 0, true, b"key")]);
    let mkv = read(&data[..], &Limits::default()).unwrap();
    assert_eq!(
        (mkv.segment_uuid, mkv.prev_uuid, mkv.next_uuid),
        (None, None, None)
    );
    for id in [
        ids::SEGMENT_UUID,
        ids::MASTERING_METADATA,
        ids::STEREO_MODE,
        ids::PROJECTION,
        ids::MAX_BLOCK_ADDITION_ID,
        ids::BLOCK_ADDITIONS,
    ] {
        let mut bytes = Vec::new();
        element::id(&mut bytes, id);
        assert!(
            !data.windows(bytes.len()).any(|w| w == bytes),
            "{id:X} is written"
        );
    }
}

/// Whether a writer for `contents` is refused for what it's given.
fn refused_for(contents: &Contents<'_>) -> bool {
    let made = Writer::new(Cursor::new(Vec::new()), contents, &Limits::default());
    matches!(made, Err(WriteError::Input(_)))
}

#[test]
fn refuses_a_uuid_of_all_zeros() {
    let tracks = tracks();
    let base = plain(&tracks);
    assert!(!refused_for(&base));
    let zero = Some([0; 16]);
    for (what, contents) in [
        (
            "segment",
            Contents {
                segment_uuid: zero,
                ..base
            },
        ),
        (
            "previous",
            Contents {
                prev_uuid: zero,
                ..base
            },
        ),
        (
            "next",
            Contents {
                next_uuid: zero,
                ..base
            },
        ),
    ] {
        assert!(refused_for(&contents), "{what}");
    }
    let mut chapters = chapters();
    chapters[0].chapters[0].segment_uuid = zero;
    assert!(
        refused_for(&Contents {
            chapters: &chapters,
            ..base
        }),
        "chapter"
    );
}

#[test]
fn refuses_mastering_values_and_rotations_out_of_range() {
    let tracks = tracks();
    let base = plain(&tracks);
    let mastering = |set: fn(&mut Mastering)| {
        let mut tracks = tracks.clone();
        let colour = tracks[0].video.as_mut().unwrap().colour.as_mut().unwrap();
        let mut m = Mastering::default();
        set(&mut m);
        colour.mastering = Some(m);
        tracks
    };
    let bad: [fn(&mut Mastering); 6] = [
        |m| m.red_x = Some(1.5),
        |m| m.white_y = Some(-0.01),
        |m| m.green_x = Some(f64::NAN),
        |m| m.luminance_max = Some(f64::INFINITY),
        |m| m.luminance_min = Some(-1.0),
        |m| m.luminance_max = Some(f64::NAN),
    ];
    for set in bad {
        let tracks = mastering(set);
        assert!(refused_for(&Contents {
            tracks: &tracks,
            ..base
        }));
    }
    let edge = mastering(|m| {
        m.red_x = Some(0.0);
        m.red_y = Some(1.0);
        m.luminance_max = Some(0.0);
    });
    assert!(!refused_for(&Contents {
        tracks: &edge,
        ..base
    }));
    for (yaw, pitch, roll) in [(180.5, 0.0, 0.0), (0.0, 90.5, 0.0), (0.0, 0.0, f64::NAN)] {
        let mut tracks = tracks.clone();
        tracks[0].video.as_mut().unwrap().projection = Some(Projection {
            kind: 0,
            private: Vec::new(),
            yaw,
            pitch,
            roll,
        });
        let contents = Contents {
            tracks: &tracks,
            ..base
        };
        assert!(refused_for(&contents), "{yaw} {pitch} {roll}");
    }
}

#[test]
fn refuses_a_block_add_id_of_zero_and_additions_inside_a_lace() {
    let tracks = tracks();
    let base = plain(&tracks);
    let refused = |r: Result<(), WriteError>| matches!(r, Err(WriteError::Input(_)));
    let more = |id| BlockMore {
        id,
        data: b"x".to_vec(),
    };
    let new = || Writer::new(Cursor::new(Vec::new()), &base, &Limits::default()).unwrap();
    let zero = Frame {
        additions: vec![more(0)],
        ..frame(1, 0, true, b"x")
    };
    assert!(refused(new().frame(zero)), "a BlockAddID of 0");
    let mut w = new();
    w.frame(Frame {
        lace: Lace { index: 0, count: 2 },
        ..frame(2, 0, true, b"x")
    })
    .unwrap();
    let second = Frame {
        lace: Lace { index: 1, count: 2 },
        additions: vec![more(1)],
        ..frame(2, 0, true, b"x")
    };
    assert!(
        refused(w.frame(second)),
        "additions on a lace's second frame"
    );
}
