use std::ffi::OsString;

use pieria_core::Limits;
use pieria_subs::styles::YcbcrMatrix;

use crate::testing::{Built, Subtitle, VideoTrack, ass_track, crates, matroska, saved, write};
use pieria_gpu::picture::burn::Overlays;

use super::super::{Burner, Kind, Script, Streams, Timing};

const S: i64 = 1_000_000_000;

fn burn_ass() -> (OsString, String) {
    let path = crates().join("pieria-gpu/tests/files/burn.ass");
    let text = std::fs::read_to_string(&path).unwrap();
    (path.into_os_string(), text)
}

fn fonts_dir() -> OsString {
    crates()
        .join("pieria-ass/tests/files/fonts")
        .into_os_string()
}

fn lato(name: &str) -> Vec<u8> {
    std::fs::read(crates().join("pieria-ass/tests/files/fonts").join(name)).unwrap()
}

fn subtitles(stream: Option<usize>) -> Streams {
    Streams {
        subtitles: stream,
        video: None,
    }
}

fn read(path: &OsString, stream: Option<usize>) -> Result<Script, crate::Failure> {
    Script::read_stream(path, subtitles(stream), None, &Limits::default())
}

fn text(script: &Script) -> &pieria_subs::Subtitles {
    match &script.kind {
        Kind::Text(subtitles) => subtitles,
        Kind::Pictures(_) => panic!("pictures, not text"),
    }
}

/// Each event's start, duration and text.
fn events(script: &Script) -> Vec<(i64, i64, String)> {
    text(script)
        .events
        .iter()
        .map(|e| (e.start_ns, e.duration_ns, e.text.clone()))
        .collect()
}

#[test]
fn reads_an_ass_track_as_its_file_reads() {
    let (path, script) = burn_ass();
    let from_file = read(&path, None).unwrap();
    for (codec, shift) in [("S_TEXT/ASS", 0), ("S_TEXT/ASS", 2_500), ("S_ASS", 40)] {
        let mkv = matroska(Some(shift), &ass_track(codec, &script, shift), &[]);
        let path = saved(&format!("ass-{shift}.mkv"), &mkv);
        // The video track is stream 0; the first subtitle stream is taken by default.
        for stream in [Some(1), None] {
            let from_track = read(&path, stream).unwrap();
            // The script from CodecPrivate, each block's fields from ReadOrder on, timed by the
            // block and its duration, from the video's first picture.
            assert_eq!(text(&from_track), text(&from_file), "{codec} {shift}");
            assert_eq!(from_track.ycbcr, YcbcrMatrix::Video, "`YCbCr Matrix: None`");
        }
    }
}

#[test]
fn reads_an_ssa_track_as_its_file_reads() {
    let path = crates().join("pieria-subs/tests/files/old.ssa");
    let script = std::fs::read_to_string(&path).unwrap();
    let from_file = read(&path.into_os_string(), None).unwrap();
    let mkv = matroska(None, &ass_track("S_TEXT/SSA", &script, 0), &[]);
    let from_track = read(&saved("ssa.mkv", &mkv), None).unwrap();
    assert_eq!(text(&from_track), text(&from_file));
    assert_eq!(
        events(&from_track)[0],
        (S, S, "An old line, with a comma".to_owned())
    );
    assert_eq!(
        from_track.ycbcr,
        YcbcrMatrix::Bt601 { full_range: false },
        "no YCbCr Matrix"
    );
}

#[test]
fn times_subrip_blocks_without_a_duration_until_the_next() {
    let subtitle = |default_duration_ns| Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns,
        blocks: vec![
            (1_000, None, b"one".to_vec()),
            (3_000, None, b"two".to_vec()),
            (3_000, None, b"also two".to_vec()),
            (5_000, Some(500), b"three".to_vec()),
            (6_000, None, b"last".to_vec()),
        ],
    };
    // Without a video track, the file's own times. The last runs to the segment's end, at 7 s
    // as the writer sets it (the block's start plus the gap before it).
    let script = read(
        &saved("srt.mkv", &matroska(None, &subtitle(None), &[])),
        None,
    )
    .unwrap();
    let ends: Vec<(i64, i64)> = events(&script).iter().map(|e| (e.0, e.1)).collect();
    assert_eq!(
        ends,
        [
            (S, 2 * S),
            (3 * S, 2 * S),
            (3 * S, 2 * S),
            (5 * S, S / 2),
            (6 * S, S)
        ]
    );
    assert_eq!(script.ycbcr, YcbcrMatrix::Bt601 { full_range: false });
    // With a DefaultDuration, that, where a block has no BlockDuration; and the video's first
    // picture, at 0.5 s, is time zero.
    let mkv = matroska(Some(500), &subtitle(Some(700_000_000)), &[]);
    let script = read(&saved("srt-default.mkv", &mkv), None).unwrap();
    let ends: Vec<(i64, i64)> = events(&script).iter().map(|e| (e.0, e.1)).collect();
    assert_eq!(
        ends,
        [
            (S / 2, 7 * S / 10),
            (5 * S / 2, 7 * S / 10),
            (5 * S / 2, 7 * S / 10),
            (9 * S / 2, S / 2),
            (11 * S / 2, 7 * S / 10)
        ]
    );
}

#[test]
fn draws_the_same_bitmaps_from_a_track_as_from_its_file() {
    // burn.ass with Lato attached, against the file with the fonts folder: every picture's
    // bitmaps are the same, with the video's first picture at 0 and at 2.5 s.
    let (path, script) = burn_ass();
    let (regular, italic) = (lato("Lato-Regular.ttf"), lato("Lato-RegularItalic.ttf"));
    let attached: [(&str, &str, &[u8]); 3] = [
        ("Lato-Regular.ttf", "application/x-truetype-font", &regular),
        ("notes.txt", "text/plain", b"not a font"),
        ("italic", "font/ttf", &italic),
    ];
    let from_file = Script::read_stream(
        &path,
        Streams::default(),
        Some(&fonts_dir()),
        &Limits::default(),
    );
    let from_file = from_file.unwrap();
    for shift in [0, 2_500] {
        let mkv = matroska(
            Some(shift),
            &ass_track("S_TEXT/ASS", &script, shift),
            &attached,
        );
        let from_track = read(&saved(&format!("fonts-{shift}.mkv"), &mkv), Some(1)).unwrap();
        assert_eq!(from_track.fonts, from_file.fonts, "the fonts, not the note");
        let timing = || Timing::Rate((1, 4));
        let mut track = Burner::new(from_track, timing());
        let mut file = Burner::new(from_file.clone(), timing());
        let mut drawn = 0;
        for index in 0..14 {
            let (a, b) = (
                track.bitmaps(index, [640, 360]).unwrap(),
                file.bitmaps(index, [640, 360]).unwrap(),
            );
            let summary = |bitmaps: &[pieria_gpu::picture::burn::Bitmap]| -> Vec<_> {
                bitmaps
                    .iter()
                    .map(|b| (b.x, b.y, b.width, b.height, b.alpha, b.pixels.to_vec()))
                    .collect()
            };
            assert_eq!(summary(&a), summary(&b), "picture {index}, shift {shift}");
            drawn += usize::from(!a.is_empty());
        }
        assert_eq!(drawn, 12, "every picture until 3 s");
    }
}

#[test]
fn takes_attached_fonts_only_within_the_room_left() {
    let (_, script) = burn_ass();
    let regular = lato("Lato-Regular.ttf");
    let attached: [(&str, &str, &[u8]); 3] = [
        ("a.ttf", "font/ttf", &regular),
        ("fake.ttf", "font/ttf", b"text that names itself a font"),
        ("b.otf", "font/otf", &regular),
    ];
    let mkv = matroska(None, &ass_track("S_TEXT/ASS", &script, 0), &attached);
    let path = saved("room.mkv", &mkv);
    let file = std::fs::File::open(&*path).unwrap();
    let size = regular.len() as u64;
    let fonts = |room| {
        super::read(&file, Streams::default(), room, &Limits::default())
            .unwrap()
            .fonts
    };
    assert_eq!(fonts((10, 10 * size)).len(), 2, "not the text named a font");
    assert_eq!(fonts((1, 10 * size)).len(), 1, "one more font");
    assert_eq!(fonts((10, 2 * size - 1)).len(), 1, "one more font's bytes");
    assert!(fonts((10, size - 1)).is_empty());
    // After `--fonts`' own fonts, which the file's can't crowd out.
    let dir = fonts_dir();
    let script =
        Script::read_stream(&path, Streams::default(), Some(&dir), &Limits::default()).unwrap();
    let names = ["Lato-Regular.ttf", "Lato-RegularItalic.ttf"];
    let given: Vec<Vec<u8>> = names.iter().map(|n| lato(n)).collect();
    assert_eq!(script.fonts.len(), 4);
    assert_eq!(*script.fonts[0], given[0]);
    assert_eq!(*script.fonts[1], given[1]);
    assert_eq!(*script.fonts[2], regular);
}

#[test]
fn searches_the_files_fonts_before_those_given() {
    let (_, script) = burn_ass();
    let regular = lato("Lato-Regular.ttf");
    let attached: [(&str, &str, &[u8]); 1] = [("a.ttf", "font/ttf", &regular)];
    let mkv = matroska(None, &ass_track("S_TEXT/ASS", &script, 0), &attached);
    let path = saved("order.mkv", &mkv);
    let script = Script::read_stream(
        &path,
        Streams::default(),
        Some(&fonts_dir()),
        &Limits::default(),
    )
    .unwrap();
    let sources = script.sources();
    assert_eq!(sources.attached.len(), 1);
    assert_eq!(*sources.attached[0], regular);
    assert_eq!(sources.given.len(), 2, "the two fonts of --fonts");
}

#[test]
fn refuses_streams_that_are_not_subtitles_and_files_that_are_not_matroska() {
    let (path, script) = burn_ass();
    let mkv = saved(
        "streams.mkv",
        &matroska(Some(0), &ass_track("S_TEXT/ASS", &script, 0), &[]),
    );
    let code = |path: &OsString, stream| read(path, stream).err().map(|f| f.code);
    assert_eq!(code(&mkv, Some(0)), Some(4), "the video stream");
    assert_eq!(code(&mkv, Some(2)), Some(4), "no such stream");
    assert_eq!(
        code(&path, Some(1)),
        Some(4),
        "a subtitle file's only stream is 0"
    );
    assert!(read(&path, Some(0)).is_ok());
    let no_subtitles = Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: Vec::new(),
    };
    let mut bytes = matroska(Some(0), &no_subtitles, &[]);
    assert!(
        read(&saved("empty.mkv", &bytes), None).is_ok(),
        "a track without blocks"
    );
    let mp4 = crates().join("pieria-subs/tests/files/timed-text.mp4");
    assert_eq!(code(&mp4.into_os_string(), None), Some(4), "MP4");
    let unknown = Subtitle {
        codec_id: "S_KATE",
        ..no_subtitles
    };
    bytes = matroska(None, &unknown, &[]);
    assert_eq!(code(&saved("kate.mkv", &bytes), None), Some(4));
}

#[test]
fn holds_a_tracks_blocks_within_the_limits() {
    let blocks = (0..40)
        .map(|i| (i * 100, Some(50), vec![b'a'; 1000]))
        .collect();
    let subtitle = Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns: None,
        blocks,
    };
    let path = saved("held.mkv", &matroska(None, &subtitle, &[]));
    let within = |max_allocation, max_elements| {
        let limits = Limits {
            max_allocation,
            max_elements,
            ..Limits::default()
        };
        Script::read_stream(&path, Streams::default(), None, &limits).map(|_| ())
    };
    assert!(within(1 << 20, 1 << 16).is_ok());
    // 40 blocks of a kilobyte take more than four allocations of 8 KiB.
    assert_eq!(within(8 << 10, 1 << 16).err().map(|f| f.code), Some(5));
    assert_eq!(within(1 << 20, 20).err().map(|f| f.code), Some(5));
}

#[test]
fn reads_the_subtitle_stream_option() {
    let args =
        |text: &str| -> Vec<OsString> { text.split_whitespace().map(OsString::from).collect() };
    let options = crate::gpu_decode::options;
    let o = options(&args(
        "in.h265 -o out.yuv --subtitles in.mkv --subtitle-stream 3",
    ))
    .unwrap();
    assert_eq!(o.subtitles.as_deref(), Some("in.mkv".as_ref()));
    assert_eq!(o.subtitle_stream, Some(3));
    assert!(o.wanted.burn);
    let o = options(&args("in.h265 -o out.yuv --subtitles in.mkv")).unwrap();
    assert_eq!(o.subtitle_stream, None);
    for bad in [
        "in.h265 -o out.yuv --subtitle-stream 3",
        "in.h265 -o out.yuv --subtitles in.mkv --subtitle-stream x",
        "in.h265 -o out.yuv --subtitles in.mkv --subtitle-stream -1",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

/// `pieria gpu-decode` on `pieria-gpu`'s 10-bit H.265 test stream with `extra` arguments: the
/// pictures written.
fn gpu_decode(name: &str, extra: &[&OsString]) -> Vec<u8> {
    let input = crates().join("pieria-gpu/tests/files/hevc-main10-176x144.h265");
    let output = std::env::temp_dir().join(format!("pieria-burn-{}-{name}", std::process::id()));
    let mut args = vec![
        input.into_os_string(),
        "-o".into(),
        output.clone().into_os_string(),
    ];
    args.extend(extra.iter().map(|a| (*a).clone()));
    let options = crate::gpu_decode::options(&args).unwrap();
    let decoded = crate::gpu_decode::decode(&options);
    let pictures = std::fs::read(&output);
    let _ = std::fs::remove_file(&output);
    decoded.unwrap();
    pictures.unwrap()
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265"]
fn burns_the_same_pictures_in_from_a_track_as_from_its_file() {
    let (ass, script) = burn_ass();
    let (regular, italic) = (lato("Lato-Regular.ttf"), lato("Lato-RegularItalic.ttf"));
    let attached: [(&str, &str, &[u8]); 2] = [
        ("Lato-Regular.ttf", "font/ttf", &regular),
        ("Lato-RegularItalic.ttf", "font/ttf", &italic),
    ];
    let flag = |s: &str| OsString::from(s);
    let (subtitles, stream, fonts) = (
        flag("--subtitles"),
        flag("--subtitle-stream"),
        flag("--fonts"),
    );
    let from_file = gpu_decode("file.yuv", &[&subtitles, &ass, &fonts, &fonts_dir()]);
    for shift in [0, 2_500] {
        let mkv = matroska(
            Some(shift),
            &ass_track("S_TEXT/ASS", &script, shift),
            &attached,
        );
        let mkv = saved(&format!("gpu-{shift}.mkv"), &mkv);
        let from_track = gpu_decode("track.yuv", &[&subtitles, &mkv, &stream, &flag("1")]);
        assert!(
            from_track == from_file,
            "the track burned in as its file, shift {shift}"
        );
    }
    // A script showing nothing while the stream lasts: the pictures as processed alone.
    let late = saved("late.srt", b"1\n01:00:00,000 --> 01:00:01,000\nlate\n");
    let unburned = gpu_decode("late.yuv", &[&subtitles, &late]);
    assert_eq!(unburned.len(), from_file.len());
    assert!(unburned != from_file, "the script's text burned in");
    // A PGS track at 0 s, its 64 x 32 frame fitted to the stream's 176 x 144.
    let pgs = Subtitle {
        codec_id: "S_HDMV/PGS",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: vec![(0, None, super::super::pictures::tests::display_set(true))],
    };
    let mkv = saved("gpu-pgs.mkv", &matroska(Some(0), &pgs, &[]));
    let pictures = gpu_decode("pgs.yuv", &[&subtitles, &mkv]);
    assert_eq!(pictures.len(), unburned.len());
    assert!(pictures != unburned, "the picture subtitle burned in");
}

/// A SubRip track with one block at `at_ms`, lasting a second.
fn srt(at_ms: i64) -> Subtitle {
    Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: vec![(at_ms, Some(1_000), b"line".to_vec())],
    }
}

/// An HEVC frame of one NAL unit of `nal_unit_type`, after its four-byte length.
fn hevc(nal_unit_type: u8) -> Vec<u8> {
    vec![0, 0, 0, 3, nal_unit_type << 1, 1, 0xAA]
}

fn first_start(built: &Built<'_>, streams: Streams) -> Result<i64, crate::Failure> {
    let path = saved("first.mkv", &write(built));
    let script = Script::read_stream(&path, streams, None, &Limits::default())?;
    Ok(text(&script).events[0].start_ns)
}

#[test]
fn times_from_the_first_hevc_picture_a_decoder_puts_out() {
    // Cut before a CRA picture: a trailing picture first, then the CRA picture at 1 s, then
    // its RASL pictures, shown before it but skipped by a decoder starting there.
    let frames = vec![
        (880, hevc(1)),
        (1_000, hevc(21)),
        (920, hevc(8)),
        (960, hevc(8)),
        (1_040, hevc(1)),
    ];
    let video = |frames| VideoTrack {
        codec_id: "V_MPEGH/ISO/HEVC",
        private: Vec::new(),
        frames,
    };
    let built = Built {
        videos: vec![video(frames.clone())],
        subtitles: vec![srt(1_500)],
        ..Built::default()
    };
    assert_eq!(first_start(&built, Streams::default()).unwrap(), S / 2);
    // RADL pictures are put out: the earliest of them is the first.
    let mut radl = frames.clone();
    radl[2].1 = hevc(6);
    let built = Built {
        videos: vec![video(radl)],
        ..built
    };
    assert_eq!(
        first_start(&built, Streams::default()).unwrap(),
        580 * S / 1000
    );
    // No picture a decoder would put out among the first frames: refused.
    let skipped = vec![(920, hevc(8)), (960, hevc(1))];
    let built = Built {
        videos: vec![video(skipped)],
        ..built
    };
    assert_eq!(
        first_start(&built, Streams::default())
            .err()
            .map(|f| f.code),
        Some(4)
    );
}

#[test]
fn needs_the_video_stream_named_when_there_are_several() {
    let built = Built {
        videos: vec![VideoTrack::from(0), VideoTrack::from(1_000)],
        subtitles: vec![srt(1_500)],
        ..Built::default()
    };
    let code = |streams| first_start(&built, streams).err().map(|f| f.code);
    assert_eq!(code(Streams::default()), Some(4), "which video?");
    let video = |video| Streams {
        subtitles: None,
        video: Some(video),
    };
    assert_eq!(first_start(&built, video(0)).unwrap(), 3 * S / 2);
    assert_eq!(first_start(&built, video(1)).unwrap(), S / 2);
    assert_eq!(code(video(2)), Some(4), "the subtitle stream");
    assert_eq!(code(video(3)), Some(4), "no such stream");
    // A subtitle file has no video stream to name.
    let (ass, _) = burn_ass();
    let refused = Script::read_stream(&ass, video(0), None, &Limits::default());
    assert_eq!(refused.err().map(|f| f.code), Some(4));
}

#[test]
fn takes_the_first_subtitle_stream_pieria_burns_in_by_default() {
    let kate = Subtitle {
        codec_id: "S_KATE",
        ..srt(500)
    };
    let built = Built {
        subtitles: vec![kate, srt(2_000)],
        ..Built::default()
    };
    assert_eq!(first_start(&built, Streams::default()).unwrap(), 2 * S);
    let named = Streams {
        subtitles: Some(0),
        video: None,
    };
    assert_eq!(first_start(&built, named).err().map(|f| f.code), Some(4));
}

#[test]
fn reads_a_matroska_file_as_one_whatever_its_title_says() {
    // A title that reads as a SubRip timing line near the file's start.
    let (_, script) = burn_ass();
    let built = Built {
        title: Some("1\n00:00:01,000 --> 00:00:02,000\nnot a subtitle\n"),
        subtitles: vec![ass_track("S_TEXT/ASS", &script, 0)],
        ..Built::default()
    };
    let path = saved("title.mkv", &write(&built));
    let head = std::fs::read(&*path).unwrap();
    assert!(
        pieria_subs::format(&head[..4096.min(head.len())]).is_some(),
        "it does"
    );
    let script = read(&path, None).unwrap();
    assert!(
        text(&script).script.is_some(),
        "the ASS track, not the title"
    );
}

#[test]
fn reads_on_to_the_first_irap_picture_of_a_stream_cut_mid_gop() {
    // 40 trailing pictures, then a CRA picture at 2 s: more than 16 before it.
    let video = |count: i64| {
        let mut frames: Vec<(i64, Vec<u8>)> = (0..count).map(|i| (i * 40, hevc(1))).collect();
        frames.push((count * 40 + 400, hevc(21)));
        frames.push((count * 40 + 440, hevc(1)));
        VideoTrack {
            codec_id: "V_MPEGH/ISO/HEVC",
            private: Vec::new(),
            frames,
        }
    };
    let built = Built {
        videos: vec![video(40)],
        subtitles: vec![srt(2_500)],
        ..Built::default()
    };
    assert_eq!(first_start(&built, Streams::default()).unwrap(), S / 2);
    // No IRAP picture within 1,024 frames: refused, clearly.
    let built = Built {
        videos: vec![video(1_100)],
        ..built
    };
    assert_eq!(
        first_start(&built, Streams::default())
            .err()
            .map(|f| f.code),
        Some(4)
    );
}
