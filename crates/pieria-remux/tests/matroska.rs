//! Copies MP4 test files into Matroska with [`pieria_remux::to_matroska`] and reads each copy back
//! with `pieria-mkv`: every sample's bytes in order, each codec's record as its codec private
//! data, times on the movie's timeline in milliseconds, codec delay and padding where the edit
//! list says, languages and default flags, HDR metadata, rotation, Dolby Vision configuration and
//! chapters. ffmpeg's own copies of these files, read by ffprobe, gave the same packet times,
//! sizes and hashes (`docs/observations/mp4-to-matroska.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::float_cmp,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use pieria_core::{Error, Limits};
use pieria_mkv::{Frame, Matroska, WriteError, each_frame};
use pieria_probe::Report;
use pieria_remux::{File, to_matroska};

fn path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

/// The MP4 file `name` read, its probe report, and its copy of `streams` (all if None) read
/// back with its frames.
fn copied(name: &str, streams: Option<&[usize]>) -> (Report, Matroska, Vec<Frame>) {
    let data = std::fs::read(path(name)).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let all: Vec<usize> = (0..report.streams.len()).collect();
    let streams = streams.unwrap_or(&all);
    let out = to_matroska(
        &data[..],
        &File::Mp4(&movie),
        &report,
        streams,
        Cursor::new(Vec::new()),
        &limits,
    )
    .unwrap()
    .into_inner();
    let mkv = pieria_mkv::read(&out[..], &limits).unwrap();
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    let mut frames = Vec::new();
    each_frame(&out[..], &mkv, &numbers, None, &limits, |f| {
        frames.push(f);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (report, mkv, frames)
}

/// The samples of MP4 track `id`, each its bytes and presentation time, in decode order.
fn samples(name: &str, id: u32) -> Vec<(Vec<u8>, i64)> {
    let data = std::fs::read(path(name)).unwrap();
    let movie = pieria_mp4::read(&data[..], &Limits::default()).unwrap();
    let mut out = Vec::new();
    pieria_mp4::each_sample(&data[..], &movie, &[id], None, &Limits::default(), |s| {
        out.push((s.data, s.sample.presentation_time));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

fn of_track(frames: &[Frame], track: u64) -> Vec<&Frame> {
    frames.iter().filter(|f| f.track == track).collect()
}

#[test]
fn every_sample_is_copied_with_its_codecs_record() {
    let name = "tests/files/h264-bframes.mp4";
    let (_, mkv, frames) = copied(name, None);
    assert_eq!(mkv.info.timestamp_scale, 1_000_000);
    let codecs: Vec<&str> = mkv.tracks.iter().map(|t| t.codec_id.as_str()).collect();
    assert_eq!(codecs, ["V_MPEG4/ISO/AVC", "A_AAC"]);
    let data = std::fs::read(path(name)).unwrap();
    let movie = pieria_mp4::read(&data[..], &Limits::default()).unwrap();
    let entry = |t: usize| &movie.tracks[t].entries[0];
    assert_eq!(mkv.tracks[0].codec_private, entry(0).atom(b"avcC").unwrap());
    // AAC's AudioSpecificConfig, from its esds: LC at 48 kHz, mono.
    assert_eq!(mkv.tracks[1].codec_private, [0x11, 0x88, 0x56, 0xE5, 0x00]);
    for (number, id) in [(1, 1), (2, 2)] {
        let copied: Vec<&[u8]> = of_track(&frames, number)
            .iter()
            .map(|f| f.data.as_slice())
            .collect();
        let source = samples(name, id);
        let source: Vec<&[u8]> = source.iter().map(|(d, _)| d.as_slice()).collect();
        assert_eq!(copied, source, "track {number}");
    }
    // Samples are interleaved by decode time, so neither track runs far ahead.
    let first_audio = frames.iter().position(|f| f.track == 2).unwrap();
    assert!(first_audio < 4);
}

#[test]
fn times_are_on_the_timeline_with_the_priming_as_codec_delay() {
    let (_, mkv, frames) = copied("tests/files/h264-bframes.mp4", None);
    // The video's edit list starts its media 2672 ticks of 16 kHz in: the first frame shows at 0.
    let video = of_track(&frames, 1);
    assert_eq!(video[0].timestamp, 0);
    assert!(video[0].keyframe);
    // The audio's starts 1008 samples of 48 kHz in, 21 ms: its codec delay, which its blocks'
    // times carry, as ffmpeg writes them.
    assert_eq!(mkv.tracks[1].codec_delay_ns, 21_000_000);
    let audio = of_track(&frames, 2);
    assert_eq!(audio[0].timestamp, 0);
    // Sample 2 shows at 16 ticks (0 ms) and sample 3 at 1040 (21.7 ms): plus the delay.
    assert_eq!((audio[1].timestamp, audio[2].timestamp), (21, 43));
    assert_eq!(mkv.tracks[1].default_duration_ns, Some(21_333_333));
    assert_eq!(mkv.tracks[0].default_duration_ns, Some(83_333_333));
    // The last frame's table gives it 528 of its 1024 samples: it lasts 11 ms, the rest padding.
    let last = audio.last().unwrap();
    assert_eq!(last.duration, Some(11));
    assert_eq!(last.discard_padding, Some(10_333_333));
    assert!(
        audio[1..audio.len() - 1]
            .iter()
            .all(|f| f.duration.is_none())
    );
}

#[test]
fn languages_and_default_flags_are_kept() {
    let (_, mkv, _) = copied("tests/files/h264-languages.mp4", None);
    let said: Vec<(&str, bool)> = mkv
        .tracks
        .iter()
        .map(|t| (t.language.as_str(), t.default))
        .collect();
    // MP4's ISO 639-2/T codes in the bibliographic form Matroska's element holds.
    assert_eq!(said, [("und", true), ("ger", false), ("fre", true)]);
}

#[test]
fn chosen_streams_are_numbered_in_the_order_given() {
    let (_, mkv, frames) = copied("tests/files/h264-languages.mp4", Some(&[2, 0]));
    let said: Vec<(u64, &str)> = mkv
        .tracks
        .iter()
        .map(|t| (t.number, t.language.as_str()))
        .collect();
    assert_eq!(said, [(1, "fre"), (2, "und")]);
    assert_eq!(
        of_track(&frames, 2).len(),
        samples("tests/files/h264-languages.mp4", 1).len()
    );
}

#[test]
fn hdr_metadata_and_rotation_are_kept() {
    let (_, mkv, _) = copied("tests/files/hevc-hdr.mp4", None);
    let video = mkv.tracks[0].video.as_ref().unwrap();
    let colour = video.colour.unwrap();
    // BT.2020 primaries and matrix, PQ, limited range, from `colr`.
    assert_eq!(
        (
            colour.primaries,
            colour.transfer_characteristics,
            colour.matrix_coefficients,
            colour.range
        ),
        (9, 16, 9, 1)
    );
    assert_eq!((colour.max_cll, colour.max_fall), (Some(1000), Some(400)));
    let m = colour.mastering.unwrap();
    let primaries = [m.red_x, m.red_y, m.green_x, m.green_y, m.blue_x, m.blue_y];
    let expected = [0.68, 0.32, 0.265, 0.69, 0.15, 0.06];
    assert_eq!(primaries, expected.map(Some));
    assert_eq!((m.white_x, m.white_y), (Some(0.3127), Some(0.329)));
    assert_eq!(
        (m.luminance_max, m.luminance_min),
        (Some(1000.0), Some(0.0001))
    );
    // Made with a rotation of 90 degrees, which MP4 keeps in the track header's matrix.
    assert_eq!(video.projection.as_ref().unwrap().roll, 90.0);
}

#[test]
fn dolby_vision_configuration_is_a_block_addition_mapping() {
    let name = "tests/files/dolby-vision-81.mp4";
    let (_, mkv, _) = copied(name, None);
    let data = std::fs::read(path(name)).unwrap();
    let movie = pieria_mp4::read(&data[..], &Limits::default()).unwrap();
    let record = movie.tracks[0].entries[0].atom(b"dvvC").unwrap();
    let mapping = &mkv.tracks[0].block_additions;
    assert_eq!(mapping.len(), 1);
    assert_eq!(mapping[0].id_type, u64::from(u32::from_be_bytes(*b"dvvC")));
    assert_eq!(mapping[0].extra_data, record);
    assert_eq!(mkv.tracks[0].codec_id, "V_MPEGH/ISO/HEVC");
}

#[test]
fn an_edit_list_ending_early_leaves_out_the_frames_after_it() {
    // HE-AAC whose edit list shows 6000 of its 24 kHz media's ticks after 2112 of priming: the
    // last of its nine frames starts after that.
    let name = "../pieria-headers/tests/files/aac-he-apple.mp4";
    let (_, mkv, frames) = copied(name, None);
    assert_eq!(frames.len(), samples(name, 1).len() - 1);
    assert_eq!(mkv.tracks[0].codec_delay_ns, 88_000_000);
    assert!(frames.last().unwrap().discard_padding.is_some());
}

#[test]
fn a_chapter_list_becomes_an_edition() {
    let (report, mkv, _) = copied("../pieria-mp4/tests/files/chapters.m4a", Some(&[0]));
    let chapters = &mkv.chapters[0].chapters;
    assert_eq!(chapters.len(), report.chapters.len());
    let titles: Vec<&str> = chapters.iter().map(|c| c.titles[0].text.as_str()).collect();
    assert_eq!(titles, ["Opening", "Café scene", "Credits"]);
    assert_eq!(
        (chapters[1].start_ns, chapters[1].end_ns),
        (250_000_000, Some(600_000_000))
    );
}

#[test]
fn what_cant_be_carried_is_refused_before_anything_is_written() {
    let limits = Limits::default();
    let refused = |name: &str, streams: &[usize]| {
        let data = std::fs::read(path(name)).unwrap();
        let report = pieria_probe::probe(&data[..], &limits).unwrap();
        let movie = pieria_mp4::read(&data[..], &limits).unwrap();
        let mut out = Cursor::new(Vec::new());
        let result = to_matroska(
            &data[..],
            &File::Mp4(&movie),
            &report,
            streams,
            &mut out,
            &limits,
        );
        (result.err(), out.into_inner().is_empty())
    };
    // QuickTime's text subtitles and PCM have no mapping here.
    let text = refused("../pieria-mp4/tests/files/h264-aac-text.mp4", &[2]);
    assert!(matches!(
        text,
        (Some(WriteError::Input(Error::Unsupported { .. })), true)
    ));
    let pcm = refused("../pieria-mp4/tests/files/h264-pcm.mov", &[0, 1]);
    assert!(matches!(
        pcm,
        (Some(WriteError::Input(Error::Unsupported { .. })), true)
    ));
    // A stream named twice, or one the file doesn't have.
    let twice = refused("tests/files/h264-bframes.mp4", &[1, 1]);
    assert!(matches!(
        twice,
        (Some(WriteError::Input(Error::Invalid { .. })), true)
    ));
    let missing = refused("tests/files/h264-bframes.mp4", &[5]);
    assert!(matches!(
        missing,
        (Some(WriteError::Input(Error::Invalid { .. })), true)
    ));
}

#[test]
fn matroska_sources_copy_the_chosen_tracks() {
    let name = "tests/files/h264-bframes.mkv";
    let data = std::fs::read(path(name)).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let source = pieria_mkv::read(&data[..], &limits).unwrap();
    let out = to_matroska(
        &data[..],
        &File::Matroska(&source),
        &report,
        &[1, 0],
        Cursor::new(Vec::new()),
        &limits,
    )
    .unwrap()
    .into_inner();
    let copy = pieria_mkv::read(&out[..], &limits).unwrap();
    // In the order given, as from MP4, each keeping its number.
    let said: Vec<(u64, &str)> = copy
        .tracks
        .iter()
        .map(|t| (t.number, t.codec_id.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (report.streams[1].id, "A_AAC"),
            (report.streams[0].id, "V_MPEG4/ISO/AVC")
        ]
    );
}

#[test]
fn a_lossless_codecs_short_last_frame_carries_no_padding() {
    // FLAC's last block is shorter in its own header: nothing of it is to be dropped.
    let (_, _, frames) = copied("../pieria-audio/tests/files/flac.mp4", None);
    let last = frames.last().unwrap();
    assert_eq!(last.discard_padding, None);
    assert_eq!(last.duration, Some(116));
    // Opus's last packet decodes to a whole frame: what its table cuts is padding.
    let (_, _, frames) = copied("../pieria-audio/tests/files/opus.mp4", None);
    assert!(frames.last().unwrap().discard_padding.is_some());
}

#[test]
fn fragments_are_interleaved_by_time_whatever_order_the_file_holds_them_in() {
    // A fragmented file holding all its video fragments before all its audio fragments.
    let name = "tests/files/h264-tracks-apart.mp4";
    let data = std::fs::read(path(name)).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    assert!(movie.fragmented);
    let out = to_matroska(
        &data[..],
        &File::Mp4(&movie),
        &report,
        &[0, 1],
        Cursor::new(Vec::new()),
        &limits,
    )
    .unwrap()
    .into_inner();
    let (_, mkv, frames) = copied(name, None);
    // Stored by decode time: no block comes long before one stored ahead of it, only by the
    // video's frames held back.
    let mut latest = i64::MIN;
    for f in &frames {
        assert!(
            f.timestamp > latest.saturating_sub(500),
            "{} after {latest}",
            f.timestamp
        );
        latest = latest.max(f.timestamp);
    }
    assert_eq!(of_track(&frames, 2).len(), samples(name, 2).len());
    // So the cues, in time order, point at clusters in the order they're stored.
    let cues = pieria_mkv::read_cues(&out[..], &mkv, &limits).unwrap();
    let mut by_time: Vec<_> = cues.iter().map(|c| (c.time, c.cluster_at)).collect();
    by_time.sort_unstable();
    assert!(by_time.windows(2).all(|w| w[0].1 <= w[1].1), "{by_time:?}");
}

#[test]
fn turned_and_mirrored_pictures_get_the_projection_ffmpeg_gives_them() {
    // Yaw and roll as ffmpeg's copies of the same files hold them.
    for (name, want) in [
        ("0", None),
        ("90", Some((0.0, 90.0))),
        ("180", Some((0.0, 180.0))),
        ("270", Some((0.0, -90.0))),
        ("mirrored0", Some((180.0, 0.0))),
        ("mirrored90", Some((180.0, -90.0))),
        ("mirrored180", Some((180.0, 180.0))),
        ("mirrored270", Some((180.0, 90.0))),
        ("movie90", Some((0.0, 90.0))),
        ("movie-and-90", Some((0.0, 180.0))),
    ] {
        let name = format!("../pieria-probe/tests/files/turned-{name}.mp4");
        let (_, mkv, _) = copied(&name, None);
        let video = mkv.tracks[0].video.as_ref().unwrap();
        let projection = video.projection.as_ref();
        assert_eq!(projection.map(|p| (p.yaw, p.roll)), want, "{name}");
    }
}

#[test]
fn an_angle_between_quarter_turns_is_refused() {
    let limits = Limits::default();
    let data = std::fs::read(path("../pieria-probe/tests/files/turned-45.mp4")).unwrap();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let out = Cursor::new(Vec::new());
    let made = to_matroska(&data[..], &File::Mp4(&movie), &report, &[0], out, &limits);
    let refused = matches!(made, Err(WriteError::Input(Error::Unsupported { .. })));
    assert!(refused);
}
