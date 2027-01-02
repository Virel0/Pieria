use std::cell::Cell;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};

use pieria_probe::Codec;

use super::*;

mod indexes;
mod lost;
mod packets;

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../tests/files/", $name)).as_slice()
    };
}

fn checked(file: &[u8]) -> Report {
    let report = check(file, &Options::default(), &Limits::default()).unwrap();
    holds_together(&report);
    report
}

fn within(file: &[u8], max_bytes: u64) -> Report {
    let options = Options {
        max_bytes,
        ..Options::default()
    };
    let report = check(file, &options, &Limits::default()).unwrap();
    holds_together(&report);
    report
}

/// What must be true of every report: each finding that isn't told has one reason, none that is
/// has any, and the limit on bytes was kept.
fn holds_together(r: &Report) {
    assert!(r.bytes_read <= r.max_bytes);
    let reasons = |finding, streams: &[usize]| {
        let own = |n: &&NotTold| n.finding == finding && n.streams == streams;
        r.not_told.iter().filter(own).count()
    };
    let mut expected = 0;
    let mut told = |finding, streams: &[usize], is: bool| {
        assert_eq!(reasons(finding, streams), usize::from(!is), "{finding:?}");
        expected += usize::from(!is);
    };
    told(Finds::File, &[], r.file.is_some());
    for a in &r.audio {
        told(Finds::Silent, &[a.stream], a.silent.is_some());
        told(Finds::Damaged, &[a.stream], a.damaged.is_some());
        told(Finds::CutOff, &[a.stream], a.cut_off.is_some());
        assert_eq!(a.cut_off == Some(true), a.cut_off_hz.is_some());
    }
    for p in &r.alike {
        told(Finds::Same, &p.streams, p.same.is_some());
    }
    for s in &r.subtitles {
        told(Finds::AfterStart, &[s.stream], s.after_start.is_some());
        told(Finds::Dialogue, &[s.stream], s.dialogue.is_some());
    }
    let many = r.not_told.iter().filter(|n| n.reason == Reason::TooMany);
    assert_eq!(r.not_told.len(), expected + many.count());
}

/// Why `finding` wasn't told of `streams`.
fn why(r: &Report, finding: Finds, streams: &[usize]) -> Option<Reason> {
    let mut all = r.not_told.iter();
    all.find(|n| n.finding == finding && n.streams == streams)
        .map(|n| n.reason)
}

fn pair(r: &Report, a: usize, b: usize) -> &Pair {
    r.alike.iter().find(|p| p.streams == [a, b]).unwrap()
}

#[test]
fn one_sound_twice_is_the_same_and_a_dub_over_the_same_music_is_not() {
    let r = checked(file!("dubs.mkv"));
    // The second is in another codec, 6 dB quieter and a quarter of a second later.
    let twice = pair(&r, 1, 2);
    assert_eq!(twice.same, Some(true), "{twice:?}");
    assert_eq!(twice.passages, 5);
    assert!((twice.later_ms.unwrap() + 250.0).abs() < 1.0);
    assert!(twice.likeness.unwrap() > 0.9);
    for dub in [pair(&r, 1, 3), pair(&r, 2, 3)] {
        assert_eq!(dub.same, Some(false), "{dub:?}");
    }
    for audio in &r.audio {
        assert_eq!(audio.silent, Some(false));
        assert_eq!(audio.passages.len(), 5);
    }
    // Nearly any bytes are an Opus packet that decodes.
    assert_eq!(r.audio[0].damaged, Some(false));
    for stream in [2, 3] {
        assert_eq!(why(&r, Finds::Damaged, &[stream]), Some(Reason::Unchecked));
    }
}

#[test]
fn mp4_and_transport_streams_are_heard_at_the_same_places() {
    for file in [file!("dubs.mp4"), file!("dubs.ts")] {
        let r = checked(file);
        assert_eq!(r.audio.len(), 2);
        assert_eq!(pair(&r, 1, 2).same, Some(false));
        for audio in &r.audio {
            assert_eq!(
                (audio.silent, audio.damaged.is_some_and(|d| d)),
                (Some(false), false)
            );
            let starts: Vec<u64> = audio.passages.iter().map(|p| p.at_ms).collect();
            assert_eq!(starts.len(), 5);
            assert!(starts.is_sorted_by(|a, b| a < b), "{starts:?}");
        }
    }
}

#[test]
fn only_a_track_without_any_sound_is_silent() {
    let r = checked(file!("silent.mkv"));
    // Silence, a tone 50 dB down, and a tone that is there for three seconds.
    let silent: Vec<_> = r.audio.iter().map(|a| a.silent).collect();
    assert_eq!(silent, [Some(true), Some(false), Some(false)]);
    assert_eq!(why(&r, Finds::Same, &[1, 2]), Some(Reason::Silent));
}

#[test]
fn damaged_frames_are_told_from_whole_ones_and_from_sound_nothing_checks() {
    let r = checked(file!("damaged.mkv"));
    let damaged: Vec<_> = r.audio.iter().map(|a| a.damaged).collect();
    assert_eq!(damaged, [Some(false), Some(true), None, None]);
    assert_eq!(why(&r, Finds::Damaged, &[3]), Some(Reason::Unchecked));
    // A codec without a decoder is never good.
    let codec = &r.file.as_ref().unwrap().streams[4].codec;
    assert!(matches!(codec, Codec::Other(_)));
    for finding in [Finds::Silent, Finds::Damaged, Finds::CutOff] {
        assert_eq!(why(&r, finding, &[4]), Some(Reason::Codec));
    }
    assert_eq!(why(&r, Finds::Same, &[1, 4]), Some(Reason::Codec));
}

#[test]
fn a_lossy_sources_edge_is_found_and_dull_sound_is_left_open() {
    let r = checked(file!("cut-off.mkv"));
    let cut: Vec<_> = r.audio.iter().map(|a| a.cut_off).collect();
    assert_eq!(cut, [Some(true), Some(false), None]);
    assert!((16_000..=17_000).contains(&r.audio[0].cut_off_hz.unwrap()));
    assert_eq!(why(&r, Finds::CutOff, &[3]), Some(Reason::Dull));
}

#[test]
fn signs_are_told_from_dialogue_with_signs() {
    let r = checked(file!("subtitles.mkv"));
    let [talk, signs, early] = &r.subtitles[..] else {
        panic!("three tracks");
    };
    assert_eq!((talk.dialogue, talk.after_start), (Some(true), Some(true)));
    assert_eq!((talk.lines, talk.minutes, talk.together), (82, 12, 24));
    assert_eq!(
        (signs.dialogue, signs.after_start),
        (Some(false), Some(true))
    );
    assert_eq!(signs.placed, signs.read);
    // Lines in the first four minutes only.
    assert_eq!((early.after_start, early.lines), (Some(false), 20));
    assert_eq!(early.last_ms, Some(214_000));
}

#[test]
fn a_film_of_few_words_isnt_taken_for_signs() {
    let r = checked(file!("few-words.mkv"));
    let track = &r.subtitles[0];
    assert_eq!((track.after_start, track.dialogue), (Some(true), None));
    assert_eq!(why(&r, Finds::Dialogue, &[1]), Some(Reason::Unclear));
    assert_eq!((track.lines, track.minutes_with_lines), (3, 3));
}

#[test]
fn what_the_bytes_dont_reach_isnt_told() {
    let file = file!("dubs.mkv");
    let whole = checked(file);
    let mut told = 0;
    for most in (0..=12).map(|i| i * 50_000) {
        let r = within(file, most);
        // Whatever is told is what the whole file tells.
        for (a, b) in r.audio.iter().zip(&whole.audio) {
            assert!(a.silent.is_none_or(|s| Some(s) == b.silent));
            assert!(a.damaged.is_none_or(|s| Some(s) == b.damaged));
        }
        for (a, b) in r.alike.iter().zip(&whole.alike) {
            assert!(a.same.is_none_or(|s| Some(s) == b.same), "{most}: {a:?}");
        }
        told = r.alike.iter().filter(|p| p.same.is_some()).count();
    }
    assert_eq!(told, 3, "all at the end");
    let r = within(file, 0);
    assert!(r.file.is_none());
    assert_eq!(why(&r, Finds::File, &[]), Some(Reason::Bytes));
    let r = within(file, 100_000);
    assert!(r.file.is_some());
    assert_eq!(why(&r, Finds::Damaged, &[1]), Some(Reason::Bytes));
}

/// A source that takes its time, and may fail from some read on.
struct Slow<'a> {
    data: &'a [u8],
    pause: Duration,
    reads: AtomicU64,
    fails_at: u64,
}

impl Source for Slow<'_> {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(self.pause);
        if self.reads.fetch_add(1, Ordering::Relaxed) >= self.fails_at {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        self.data.read_at(offset, buf)
    }
}

fn slow(data: &[u8], pause: u64, fails_at: u64) -> Slow<'_> {
    Slow {
        data,
        pause: Duration::from_millis(pause),
        reads: AtomicU64::new(0),
        fails_at,
    }
}

#[test]
fn the_time_is_kept_with_a_slow_source() {
    let source = slow(file!("dubs.mkv"), 40, u64::MAX);
    for (ms, described) in [(0, false), (20, false), (200, true)] {
        let options = Options {
            max_time: Duration::from_millis(ms),
            ..Options::default()
        };
        let r = check(&source, &options, &Limits::default()).unwrap();
        holds_together(&r);
        // No more than the read that was under way, with room for a busy machine.
        assert!(r.elapsed_ms < ms + 2000, "{}", r.elapsed_ms);
        if !described {
            assert_eq!(why(&r, Finds::File, &[]), Some(Reason::Time));
        } else if r.file.is_some() {
            assert_eq!(why(&r, Finds::Damaged, &[3]), Some(Reason::Time));
        }
    }
}

#[test]
fn a_source_that_fails_gives_no_report() {
    let file = file!("dubs.mkv");
    let reads = Cell::new(0);
    for fails_at in 0.. {
        let source = slow(file, 0, fails_at);
        match check(&source, &Options::default(), &Limits::default()) {
            Err(Error::Read { kind, .. }) => assert_eq!(kind, io::ErrorKind::ConnectionReset),
            Err(e) => panic!("{e:?}"),
            Ok(r) => {
                assert_eq!(r.reads, fails_at, "only once every read succeeds");
                break;
            }
        }
        reads.set(fails_at);
    }
    assert!(reads.get() > 5);
}

#[test]
fn a_file_cut_short_is_missing_its_end_not_silent_there() {
    let file = file!("silent.mkv");
    for part in [1, 2, 3] {
        let cut = &file[..file.len() * part / 4];
        let r = checked(cut);
        // The silent track may sound where the file no longer goes.
        assert_eq!(r.audio[0].silent, None, "{part}");
        assert_ne!(r.audio[1].damaged, Some(false), "{part}");
    }
}

#[test]
fn hostile_bytes_end_in_a_report_or_an_error() {
    let files = [
        file!("dubs.ts"),
        file!("dubs.mp4"),
        file!("damaged.mkv"),
        file!("subtitles.mkv"),
    ];
    let mut state = 11_u32;
    for file in files {
        for _ in 0..6 {
            let mut bytes = file.to_vec();
            for _ in 0..40 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = state as usize % bytes.len();
                bytes[at] = (state >> 24) as u8;
                // The header more than the rest.
                bytes[at % 2000] ^= (state >> 16) as u8 & 1;
            }
            if let Ok(r) = check(&bytes, &Options::default(), &Limits::default()) {
                holds_together(&r);
            }
        }
    }
}

#[test]
fn what_isnt_media_fails_as_the_probe_does() {
    let text = b"Just some text, longer than any signature there is.".repeat(50);
    let limits = Limits::default();
    let expected = pieria_probe::probe(&text, &limits).unwrap_err();
    let failed = check(&text, &Options::default(), &limits).unwrap_err();
    assert_eq!(failed, expected);
}

#[test]
fn files_whose_reader_steps_over_damage_silently_arent_called_whole() {
    for file in [
        include_bytes!("../../pieria-audio/tests/files/vorbis.ogg").as_slice(),
        include_bytes!("../../pieria-audio/tests/files/wavpack.wv").as_slice(),
    ] {
        let r = checked(file);
        assert_eq!(why(&r, Finds::Damaged, &[0]), Some(Reason::Unchecked));
        assert_eq!(r.audio[0].silent, Some(false));
    }
}

/// A Matroska file whose cues read as an element nobody knows.
fn without_cues(file: &[u8]) -> Vec<u8> {
    let mut file = file.to_vec();
    let found: Vec<usize> = (0..file.len() - 4)
        .filter(|&i| file[i..i + 4] == [0x1C, 0x53, 0xBB, 0x6B])
        .collect();
    assert!(!found.is_empty());
    for at in found {
        file[at + 3] = 0x6C;
    }
    file
}

#[test]
fn a_file_without_cues_is_still_sampled_and_its_lines_counted() {
    let r = checked(&without_cues(file!("dubs.mkv")));
    assert_eq!(pair(&r, 1, 2).same, Some(true));
    assert_eq!(pair(&r, 1, 3).same, Some(false));
    assert!(r.audio.iter().all(|a| a.passages.len() == 5));

    let r = checked(&without_cues(file!("subtitles.mkv")));
    let whole = r.subtitles.iter().all(|s| s.counted == Counted::Whole);
    assert!(whole, "a small file");
    let dialogue: Vec<_> = r.subtitles.iter().map(|s| (s.lines, s.dialogue)).collect();
    assert_eq!(dialogue, [(82, Some(true)), (34, Some(false)), (20, None)]);
}

#[test]
fn fonts_are_named_among_the_attachments() {
    let r = checked(include_bytes!(
        "../../pieria-subs/tests/files/text-tracks.mkv"
    ));
    // Two fonts and a text file.
    assert_eq!(r.file.unwrap().attachments.len(), 3);
    assert_eq!(r.fonts, [0, 1]);
}
