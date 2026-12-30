//! AV1 put out by the processor's encoder, at 8 and 10 bits.

use pieria_headers::av1::{FrameType, OBU_SEQUENCE_HEADER, Stream, obus};

use super::hevc::{PQ, TEN, apart, from_starts, starts};
use super::*;

mod described;

/// The OBU type of a temporal delimiter (6.2.2), which a container's samples leave out.
const TEMPORAL_DELIMITER: u8 = 2;

/// A sample of a segment: when it's shown, in 90 kHz ticks, whether playback may start at it, and
/// its bytes.
#[derive(Debug, PartialEq, Clone)]
struct Unit {
    shown: i64,
    key: bool,
    data: Vec<u8>,
}

/// The units of `seg{n}.m4s` in `dir`, joined to its init segment.
fn units(dir: &Path, n: usize) -> Vec<Unit> {
    let mut whole = std::fs::read(dir.join("init.mp4")).unwrap();
    whole.extend(std::fs::read(dir.join(format!("seg{n}.m4s"))).unwrap());
    let limits = Limits::default();
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    let mut out = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[1], None, &limits, |s| {
        // Nothing is put out in another order.
        assert_eq!(s.sample.decode_time as i64, s.sample.presentation_time);
        out.push(Unit {
            shown: s.sample.presentation_time,
            key: s.sample.sync,
            data: s.data.clone(),
        });
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// How many pictures `segment` decodes to on its own, with nothing dropped.
fn decodes_alone(segment: &[Unit]) -> usize {
    let mut decoder = pieria_av1dec::Decoder::new(&Limits::default());
    let mut pictures = 0;
    let mut sink = |_: &pieria_av1dec::Frame<'_>| {
        pictures += 1;
        Ok(())
    };
    for unit in segment {
        decoder.push(&unit.data, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    assert_eq!((decoder.units_dropped(), decoder.frames_skipped()), (0, 0));
    pictures
}

/// Checks that a segment is what a container holds of it: a key frame first, a sequence header in
/// key frames' units alone, and no temporal delimiter anywhere.
fn is_as_stored(segment: &[Unit]) {
    let mut reader = Stream::new();
    for (n, unit) in segment.iter().enumerate() {
        let kinds: Vec<u8> = obus(&unit.data)
            .unwrap()
            .iter()
            .map(|o| o.obu_type)
            .collect();
        assert!(!kinds.contains(&TEMPORAL_DELIMITER), "{n}: {kinds:?}");
        assert_eq!(kinds[0] == OBU_SEQUENCE_HEADER, unit.key, "{n}: {kinds:?}");
        // One longer than the segments before it has another part way.
        assert!(unit.key || n > 0);
        let read = reader.temporal_unit(&unit.data, &Limits::default());
        let kind = read.unwrap()[0].header.frame_type;
        assert_eq!(kind == FrameType::Key, unit.key, "{n}");
    }
}

#[test]
fn av1_segments_start_at_key_pictures_and_decode_on_their_own() {
    for (input, depth, rate) in [
        (PYRAMID, 8, "--qp 120"),
        (PYRAMID, 8, "--bitrate 300k --rate-control cbr"),
        (TEN, 10, "--bitrate 300k"),
    ] {
        let times = source_times(input);
        let extra = format!("{} {rate} --codec av1", from_starts(input));
        let (dir, done) = run("av1", input, &extra);
        let summary = done.unwrap();
        let by = (summary.encode_api, &*summary.encoder, summary.codec);
        assert_eq!(by, ("cpu", "processor", "av1"));
        assert_eq!((summary.format, summary.bit_depth), ("fmp4", depth));
        assert_eq!(summary.pictures, times.len() as u64);
        let init = std::fs::read(dir.join("init.mp4")).unwrap();
        for kind in [b"av01", b"av1C"] {
            assert!(init.windows(4).any(|w| w == kind));
        }
        let segments = [0, 1, 2].map(|n| units(&dir, n));
        for s in &segments {
            is_as_stored(s);
            assert_eq!(decodes_alone(s), s.len(), "{input}");
        }
        let at = |ms: i64| times.iter().position(|&t| t >= ms * 90).unwrap();
        let [_, second, third] = starts(input).map(at);
        let want = [&times[..second], &times[second..third], &times[third..]];
        let shown = segments
            .each_ref()
            .map(|s| s.iter().map(|u| u.shown).collect::<Vec<_>>());
        assert_eq!(shown, want.map(<[i64]>::to_vec));

        // A later run's segments follow the first's init segment, at the same times.
        let (later, done) = run("av1-later", input, &format!("{extra} --from 1"));
        assert_eq!(done.unwrap().segments, 2);
        assert_eq!(std::fs::read(later.join("init.mp4")).unwrap(), init);
        for (n, was) in segments.iter().enumerate().skip(1) {
            let now = units(&later, n);
            is_as_stored(&now);
            let shown = |s: &[Unit]| s.iter().map(|u| u.shown).collect::<Vec<_>>();
            assert_eq!(shown(&now), shown(was), "segment {n}");
        }
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(later);
    }
}

#[test]
fn every_kind_of_file_shows_each_av1_picture_at_its_time() {
    for (input, depth) in [(PYRAMID, 8), (TEN, 10)] {
        let times = source_times(input);
        let source = pictures(Path::new(&file(input)));
        for format in ["mp4", "mkv"] {
            let extra = format!("--codec av1 --qp 8 --format {format}");
            let (out, done) = run(&format!("av1-{format}"), input, &extra);
            assert_eq!(done.unwrap().bit_depth, depth);
            let got = pictures(&out);
            assert_eq!(got.len(), times.len());
            for ((got, want), (_, given)) in got.iter().zip(&times).zip(&source) {
                assert!((hls::ticks(got.0, 90_000) - want).abs() <= 90);
                let lost = apart(&got.1, given, depth);
                assert!(lost < 3.0, "{input}: {lost}");
            }
            let _ = std::fs::remove_file(out);
        }
    }
}

#[test]
fn av1_pictures_are_scaled_and_changed_in_depth_on_the_processor() {
    for (input, from, extra, size, to) in [
        (TEN, 10, "--height 72", [88, 72], 10),
        (TEN, 10, "--height 72 --depth 8", [88, 72], 8),
        (PYRAMID, 8, "--depth 10", [176, 144], 10),
        (PYRAMID, 8, "--height 216", [264, 216], 8),
        // AV1 takes the odd sizes the others don't.
        (PYRAMID, 8, "--height 71", [86, 71], 8),
        (TEN, 10, "--height 71", [86, 71], 10),
        ("mpeg2-odd-49x37.mkv", 8, "", [48, 36], 8),
    ] {
        let given = if input.contains("49x37") {
            [49, 37]
        } else {
            [176, 144]
        };
        let settings = pieria_scale::Settings {
            depth: from,
            ..scaling(given, size)
        };
        let name = format!("av1-{input}{extra}.mp4").replace([' ', '/'], "");
        let extra = format!("--codec av1 --format mp4 --qp 12 {extra}");
        let (out, done) = run(&name, input, &extra);
        let summary = done.unwrap();
        assert_eq!([summary.width, summary.height], size);
        assert_eq!((summary.bit_depth, summary.encode_api), (to, "cpu"));
        let limits = Limits::default();
        let mut scaler = match to {
            10 => pieria_scale::Scaler::deep(&settings, &limits),
            _ => pieria_scale::Scaler::new(&settings, &limits),
        }
        .unwrap();
        let source = pictures(Path::new(&file(input)));
        let coded = pictures(&out);
        assert_eq!(coded.len(), source.len());
        for ((_, coded), (_, source)) in coded.iter().zip(&source) {
            let mut scaled = Vec::new();
            scaler.picture(source, &mut scaled).unwrap();
            let lost = apart(coded, &scaled, to);
            assert!(lost < 4.0, "{input}: {extra}: {lost}");
        }
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn av1_goes_with_audio_and_from_other_codecs() {
    let extra = "--starts 0,500000000 --audio 1 --qp 120 --codec av1 --offset-ms 10000";
    let (dir, done) = run("av1-audio", "av-late-audio-176x144.mkv", extra);
    let summary = done.unwrap();
    assert_eq!(summary.segments, 2);
    assert!(summary.audio_frames > 40, "{}", summary.audio_frames);
    let _ = std::fs::remove_dir_all(dir);
    for (input, depth) in [
        ("mpeg2-open-gop-176x144.mkv", 8),
        ("av1-grain10-176x144.webm", 10),
        (PQ, 10),
    ] {
        let (dir, done) = run("av1-from", input, "--starts 0 --height 72 --codec av1");
        let summary = done.unwrap();
        assert_eq!((summary.height, summary.bit_depth), (72, depth), "{input}");
        let shown: Vec<i64> = units(&dir, 0).iter().map(|u| u.shown).collect();
        assert_eq!(shown, source_times(input));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn what_the_av1_encoder_doesnt_take_is_refused_before_anything_is_written() {
    for (extra, why) in [
        ("--qp 0", "without loss"),
        ("--bitrate 2000M", "level"),
        ("--height 16", "shrink"),
        ("--tonemap sdr --matrix bt601", "--matrix"),
    ] {
        let extra = format!("--starts 0 --codec av1 {extra}");
        let (out, done) = run("av1-refused", PYRAMID, &extra);
        let refused = done.unwrap_err();
        assert_eq!(refused.code, 4, "{extra}: {}", refused.message);
        assert!(
            refused.message.contains(why),
            "{extra}: {}",
            refused.message
        );
        assert!(!out.exists(), "{extra}");
    }
}

#[test]
fn auto_takes_the_processor_for_av1_whatever_gpu_there_is() {
    // No GPU's AV1 encoder is taken unasked, so this holds on every machine.
    for (input, extra, depth) in [(PYRAMID, "", 8), (TEN, "", 10), (TEN, "--device 0", 0)] {
        let out = std::env::temp_dir().join(format!("pieria-auto-av1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let flags = format!("--video 0 --starts 0 --codec av1 --height 72 {extra}");
        let mut args = vec![file(input), out.clone().into_os_string()];
        args.extend(flags.split_whitespace().map(OsString::from));
        let done = transcode(&options::options(&args).unwrap());
        let _ = std::fs::remove_dir_all(out);
        // A GPU named isn't stood in for.
        if depth == 0 {
            assert_eq!(done.unwrap_err().code, 4);
            continue;
        }
        let summary = done.unwrap();
        let by = (summary.encode_api, summary.codec, summary.bit_depth);
        assert_eq!(by, ("cpu", "av1", depth));
    }
}
