//! `--audio-codec`: segments whose audio is copied, against ffmpeg's copies of the same files,
//! and audio copied or encoded without loss by runs from later segments, against the full run.

use super::*;
use crate::transcode::audio::{Become, Copying, Wanted as AudioWanted};

const NO_CHANGE: AudioWanted = AudioWanted {
    stream: 1,
    codec: Become::Copy,
    channels: 2,
    bit_rate: None,
    levels: None,
    compress: None,
};

fn remux_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

/// The file at `path`, read as Matroska or MP4 by its name.
fn with_file<T>(
    path: &Path,
    then: impl FnOnce((crate::transcode::Media<'_>, &pieria_remux::File<'_>)) -> T,
) -> T {
    let limits = Limits::default();
    let source = std::fs::File::open(path).unwrap();
    if path.extension().is_some_and(|e| e == "mp4") {
        let movie = pieria_mp4::read(&source, &limits).unwrap();
        then((&source, &pieria_remux::File::Mp4(&movie)))
    } else {
        let mkv = pieria_mkv::read(&source, &limits).unwrap();
        then((&source, &pieria_remux::File::Matroska(&mkv)))
    }
}

/// The init segment and segments `from` on, starting at `starts` with a picture shown at each,
/// of the file at `path` with its second stream made `codec`.
fn segments(
    path: &Path,
    codec: Become,
    (starts, from): (&[i64], usize),
    fmp4: bool,
) -> (Vec<u8>, Vec<Vec<u8>>) {
    // Tests run side by side: a folder for each run.
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("codecs-{run}");
    let wanted = AudioWanted { codec, ..NO_CHANGE };
    let shown = (from..starts.len())
        .map(|n| Decoded {
            lent: None,
            data: vec![n as u8; BYTES],
            chroma: Default::default(),
            shared: None,
            size: SIZE,
            depth: 8,
            ns: starts[n],
            segment: n,
        })
        .collect();
    with_file(path, |opened| {
        let report = pieria_probe::probe(opened.0, &Limits::default()).unwrap();
        let sound = match codec {
            Become::Copy => Sound::Copied(Box::new(
                Copying::new(opened, &report.streams[1], fmp4).unwrap(),
            )),
            _ => Sound::Decoded(0),
        };
        let from = (starts, from);
        with_audio(&name, from, fmp4, (path, opened), (&sound, &wanted), shown)
    })
}

/// Each audio sample of an init segment and fragments: when it's decoded, how long it lasts,
/// both in ticks, and its bytes.
fn samples(init: &[u8], fragments: &[Vec<u8>], track: u32) -> Vec<(i64, u32, Vec<u8>)> {
    let whole = [init, &fragments.concat()].concat();
    let limits = Limits::default();
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    let mut out = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[track], None, &limits, |s| {
        out.push((s.sample.decode_time as i64, s.duration, s.data.clone()));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn copies_audio_into_mpeg_ts_as_ffmpeg_does() {
    // Made by ffmpeg copying both streams, a segment a keyframe: AAC that starts 21 ms before
    // the first picture, AAC at 44.1 kHz in milliseconds, whose times ffmpeg counts in samples,
    // MP3 from MP4 and E-AC-3 laced four frames to a block. The later keyframes are decoded
    // 83 ms before they're shown where there are B-frames, and ffmpeg cuts at that time.
    for (source, name, starts) in [
        ("h264-lead.mkv", "h264-lead-mkv", [0, 1_000, 2_000]),
        ("h264-aac.mkv", "h264-aac-mkv", [0, 917, 1_917]),
        ("h264-mp3.mp4", "h264-mp3-mp4", [0, 917, 1_917]),
        ("video-laced.mkv", "video-laced-mkv", [0, 917, 1_917]),
    ] {
        let starts = starts.map(|m| m * MS);
        let (_, ours) = segments(&remux_file(source), Become::Copy, (&starts, 0), false);
        for (n, ours) in ours.iter().enumerate() {
            let theirs = std::fs::read(remux_file(&format!("{name}.{n}.ts"))).unwrap();
            let (ours, theirs) = (payloads(ours, 0x101), payloads(&theirs, 0x101));
            let times = |p: &[(u64, Vec<u8>)]| p.iter().map(|(t, _)| *t).collect::<Vec<_>>();
            assert_eq!(times(&ours), times(&theirs), "{source}, segment {n}");
            assert!(ours == theirs, "{source}, segment {n}");
        }
    }
}

#[test]
fn copies_audio_into_fmp4_as_ffmpeg_does() {
    for (source, name) in [
        ("hevc-aac.mkv", "hevc-aac-mkv"),
        ("hevc-aac.mp4", "hevc-aac-mp4"),
    ] {
        // The keyframes' decode times, where ffmpeg cuts.
        let starts = [0, 792 * MS, 1_792 * MS];
        let (init, ours) = segments(&remux_file(source), Become::Copy, (&starts, 0), true);
        let theirs_init = std::fs::read(remux_file(&format!("{name}.init.mp4"))).unwrap();
        for (n, ours) in ours.iter().enumerate() {
            let theirs = std::fs::read(remux_file(&format!("{name}.{n}.m4s"))).unwrap();
            let ours = samples(&init, std::slice::from_ref(ours), 2);
            let theirs = samples(&theirs_init, &[theirs], 2);
            assert_eq!(ours.len(), theirs.len(), "{source}, segment {n}");
            for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
                assert!(a.2 == b.2, "{source}, segment {n}, frame {i}");
                // ffmpeg chains Matroska's fragments; here each starts at its first frame's
                // time, which the file stores in milliseconds (44.1 samples).
                let apart = (a.0 - b.0).abs();
                assert!(
                    apart <= 45,
                    "{source}, segment {n}, frame {i}: {apart} samples"
                );
            }
        }
    }
}

#[test]
fn a_run_from_a_later_segment_writes_the_audio_the_full_run_does() {
    let starts = [0, 400 * MS, 917 * MS, 1_500 * MS, 1_917 * MS];
    for source in ["h264-aac.mkv", "h264-mp3.mp4", "hevc-aac.mp4"] {
        for (codec, fmp4) in [
            (Become::Copy, false),
            (Become::Copy, true),
            (Become::Flac, true),
            (Become::Alac, true),
        ] {
            let path = remux_file(source);
            // What a player is given: a transport stream's frames with their times, and a
            // fragment but for its number.
            let carried = |segments: &[Vec<u8>]| -> Vec<Vec<(u64, Vec<u8>)>> {
                let of = |s: &Vec<u8>| match fmp4 {
                    true => vec![(0, [&s[..44], &s[48..]].concat())],
                    false => payloads(s, 0x101),
                };
                segments.iter().map(of).collect()
            };
            let (init, full) = segments(&path, codec, (&starts, 0), fmp4);
            for from in 1..starts.len() {
                let (later_init, later) = segments(&path, codec, (&starts, from), fmp4);
                assert!(later_init == init, "{source}, {codec:?}, from {from}: init");
                assert!(
                    carried(&later) == carried(&full[from..]),
                    "{source}, {codec:?}, fMP4 {fmp4}, from segment {from}"
                );
            }
        }
    }
}

#[test]
fn a_run_from_past_the_audios_end_still_describes_it() {
    // The file's audio ends at about 2.5 s.
    let starts = [0, 1_000 * MS, 10_000 * MS];
    let path = remux_file("h264-aac.mkv");
    for codec in [Become::Copy, Become::Flac, Become::Alac] {
        let (init, full) = segments(&path, codec, (&starts, 0), true);
        let (later_init, later) = segments(&path, codec, (&starts, 2), true);
        assert!(later_init == init, "{codec:?}");
        assert_eq!(samples(&init, &later, 2), [], "{codec:?}");
        assert_eq!(samples(&init, &full[2..], 2), [], "{codec:?}");
    }
}

#[test]
fn lossless_audio_holds_the_sources_samples() {
    // AAC decodes to floats, which
    // both codecs hold as 24 bits: each segment's frames decode to the source's samples.
    let path = remux_file("h264-aac.mkv");
    let source = std::fs::File::open(&path).unwrap();
    let mut wanted = Vec::new();
    let limits = Limits::default();
    let one = pieria_core::Threads::ONE;
    pieria_audio::each_block_threaded(&source, Some(1), &limits, one, |audio, speakers| {
        let shape = crate::convert::samples::Shape::flac(audio, speakers).unwrap();
        let mut block = Vec::new();
        crate::convert::samples::convert(audio, &shape, &mut block);
        wanted.extend(block);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let starts = [0, 917 * MS, 1_917 * MS];
    for codec in [Become::Flac, Become::Alac] {
        let (init, segments) = segments(&path, codec, (&starts, 0), true);
        let frames = samples(&init, &segments, 2);
        // Frames of 4,096 samples one after another, moved on by the offset of ten seconds.
        let mut next = 441_000;
        for (n, (at, lasts, _)) in frames.iter().enumerate() {
            assert_eq!(*at, next, "{codec:?}, frame {n}");
            next += i64::from(*lasts);
            assert!(
                *lasts == 4096 || n + 1 == frames.len(),
                "{codec:?}: {lasts}"
            );
        }
        assert_eq!((next - 441_000) as usize, wanted.len(), "{codec:?}");
        let whole = [&init[..], &segments.concat()].concat();
        let mut decoded: Vec<i32> = Vec::new();
        pieria_audio::each_block_threaded(&whole, Some(1), &limits, one, |audio, _| {
            let pieria_audio::Audio::Int(b) = audio else {
                panic!("floats from {codec:?}")
            };
            assert_eq!((b.bits_per_sample, b.channels), (24, 1));
            decoded.extend(b.samples);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert!(decoded == wanted, "{codec:?}");
    }
}
