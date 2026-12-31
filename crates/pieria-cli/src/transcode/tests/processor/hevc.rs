//! H.265 put out by the processor's encoder, at 8 and 10 bits.

use super::*;

mod described;

pub(super) const TEN: &str = "hevc-main10-176x144.mkv";
pub(super) const PQ: &str = "hevc-pq-128x96.mkv";

/// Where three segments of `input` start, in milliseconds.
pub(super) fn starts(input: &str) -> [i64; 3] {
    if input == TEN {
        [0, 120, 200]
    } else {
        [0, 400, 700]
    }
}

/// The options for them.
pub(super) fn from_starts(input: &str) -> String {
    let [a, b, c] = starts(input).map(|ms| ms * 1_000_000);
    format!("--starts {a},{b},{c}")
}

/// Whether `picture` has an H.265 unit of `kind`.
fn has(picture: &Coded, kind: u8) -> bool {
    picture.units.iter().any(|u| u[0] >> 1 == kind)
}

/// Whether it is an IDR picture with its parameter sets.
fn starts_a_segment(picture: &Coded) -> bool {
    (has(picture, 19) || has(picture, 20)) && [32, 33, 34].iter().all(|&kind| has(picture, kind))
}

/// The pictures `segment` decodes to on its own, with nothing missing or damaged.
fn decoded_alone(segment: &[Coded]) -> Vec<Vec<u8>> {
    let mut decoder = pieria_hevc::Decoder::new(&Limits::default());
    let mut pictures = Vec::new();
    let mut sink = |f: &pieria_hevc::Frame<'_>| {
        pictures.push(f.data.to_vec());
        Ok(())
    };
    for unit in segment.iter().flat_map(|p| &p.units) {
        decoder.push(unit, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    let lost = stats.missing_references + stats.skipped_slices + stats.damaged_slices;
    assert_eq!((lost, stats.concealed_blocks), (0, 0));
    pictures
}

#[test]
fn h265_segments_start_at_key_pictures_no_other_picture_reaches_across() {
    for (input, depth, rate) in [
        (PYRAMID, 8, "--qp 30"),
        (PYRAMID, 8, "--bitrate 300k --rate-control cbr"),
        (TEN, 10, "--bitrate 300k"),
    ] {
        let times = source_times(input);
        let extra = format!("{} {rate} --codec h265 --format ts", from_starts(input));
        let (dir, done) = run("h265-ts", input, &extra);
        let summary = done.unwrap();
        let by = (summary.encode_api, &*summary.encoder, summary.codec);
        assert_eq!(by, ("cpu", "processor", "h265"));
        let count = times.len() as u64;
        assert_eq!((summary.segments, summary.pictures), (3, count));
        assert_eq!(summary.bit_depth, depth);
        let segments = [0, 1, 2].map(|n| segment(&dir, n));
        for s in &segments {
            assert!(starts_a_segment(&s[0]), "{input}");
            assert_eq!(decoded_alone(s).len(), s.len(), "{input}");
        }
        let shown: Vec<Vec<i64>> = segments.iter().map(|s| in_order(s)).collect();
        let at = |ms: i64| times.iter().position(|&t| t >= ms * 90).unwrap();
        let [_, second, third] = starts(input).map(at);
        let want = [
            times[..second].to_vec(),
            times[second..third].to_vec(),
            times[third..].to_vec(),
        ];
        assert_eq!(shown, want);
        let coded: Vec<&Coded> = segments.iter().flatten().collect();
        assert!(coded.windows(2).any(|w| w[1].shown < w[0].shown));
        assert!(coded.windows(2).all(|w| w[0].decoded < w[1].decoded));
        assert!(coded.iter().all(|p| p.decoded <= p.shown));

        // A later run makes the same cuts at the same times, with the same parameter sets, though it
        // may put its B pictures elsewhere.
        let (later, done) = run("h265-later", input, &format!("{extra} --from 1"));
        assert_eq!(done.unwrap().segments, 2);
        for (n, was) in segments.iter().enumerate().skip(1) {
            let now = segment(&later, n);
            let decoded = |s: &[Coded]| -> Vec<i64> { s.iter().map(|p| p.decoded).collect() };
            assert_eq!(decoded(&now), decoded(was), "segment {n}");
            assert_eq!(in_order(&now), in_order(was), "segment {n}");
            assert!(starts_a_segment(&now[0]));
            let head = |s: &[Coded]| {
                let mut units = s[0].units.clone();
                units.retain(|u| u[0] >> 1 >= 32);
                units
            };
            assert_eq!(head(&now), head(was));
        }
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(later);
    }
}

#[test]
fn every_kind_of_file_shows_each_h265_picture_at_its_time() {
    for (input, depth) in [(PYRAMID, 8), (TEN, 10)] {
        let times = source_times(input);
        let source = pictures(Path::new(&file(input)));
        for format in ["mp4", "mkv"] {
            let extra = format!("--codec h265 --qp 8 --format {format}");
            let (out, done) = run(&format!("h265-{format}"), input, &extra);
            assert_eq!(done.unwrap().bit_depth, depth);
            let got = pictures(&out);
            assert_eq!(got.len(), times.len());
            for ((got, want), (_, given)) in got.iter().zip(&times).zip(&source) {
                assert!((hls::ticks(got.0, 90_000) - want).abs() <= 90);
                assert!(apart(&got.1, given, depth) < 2.0, "{input}");
            }
            let _ = std::fs::remove_file(out);
        }
        // fMP4's, each decoded two pictures and a millisecond sooner.
        let extra = format!(
            "{} --codec h265 --qp 30 --offset-ms 1000",
            from_starts(input)
        );
        let (dir, done) = run("h265-fmp4", input, &extra);
        assert_eq!(done.unwrap().format, "fmp4");
        let init = std::fs::read(dir.join("init.mp4")).unwrap();
        assert!(init.windows(4).any(|w| w == b"hvc1"));
        let placed = fragments(&dir, 0..3);
        assert!(placed.iter().all(|(decoded, shown)| decoded <= shown));
        let mut shown: Vec<i64> = placed.iter().map(|p| p.1 - 90_000).collect();
        assert!(shown.windows(2).any(|w| w[1] < w[0]));
        shown.sort_unstable();
        assert_eq!(shown, times);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_finer_quality_is_a_larger_file_nearer_the_source() {
    for (input, depth) in [(PYRAMID, 8), (TEN, 10)] {
        let source = pictures(Path::new(&file(input)));
        let of = |quality: u8| {
            let extra = format!("--codec h265 --format mkv --quality {quality}");
            let (out, done) = run(&format!("h265-quality-{quality}"), input, &extra);
            let summary = done.unwrap();
            let got = pictures(&out);
            assert_eq!(got.len(), source.len());
            let _ = std::fs::remove_file(out);
            let each = got.iter().zip(&source);
            let lost: f64 = each
                .map(|(got, given)| apart(&got.1, &given.1, depth))
                .sum();
            (summary.video_bytes, lost)
        };
        let (fine, coarse) = (of(12), of(32));
        assert!(
            fine.0 > coarse.0 && fine.1 < coarse.1,
            "{fine:?} {coarse:?}"
        );
    }
}

#[test]
fn a_live_speed_is_another_stream_of_the_same_pictures() {
    for (input, depth) in [(PYRAMID, 8), (TEN, 10)] {
        let source = pictures(Path::new(&file(input)));
        let of = |speed: &str| {
            let extra = format!("--codec h265 --format mkv --bitrate 400k --speed {speed}");
            let (out, done) = run(&format!("h265-speed-{speed}"), input, &extra);
            done.unwrap();
            let got = pictures(&out);
            let _ = std::fs::remove_file(out);
            got
        };
        let (usual, live) = (of("usual"), of("live"));
        assert_eq!([usual.len(), live.len()], [source.len(); 2]);
        assert!(usual != live);
        for (got, given) in live.iter().zip(&source) {
            let lost = apart(&got.1, &given.1, depth);
            assert!(lost < 100.0, "{input}: {lost}");
        }
    }
}

/// The mean square of the differences between two pictures of `depth` bits, in steps of 8 bits.
pub(super) fn apart(a: &[u8], b: &[u8], depth: u8) -> f64 {
    if depth == 8 {
        return error(a, b);
    }
    assert_eq!(a.len(), b.len());
    let value = |s: &[u8; 2]| f64::from(u16::from_le_bytes(*s) >> 6) / 4.0;
    let pairs = a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0);
    let squares = pairs.map(|(a, b)| (value(a) - value(b)).powi(2));
    squares.sum::<f64>() / (a.len() / 2) as f64
}

/// How far the pictures `transcode --codec h265` of `input` with `extra` puts out at `depth` bits
/// are from those `pieria-scale` makes of the source's as `settings` say.
fn h265_errors(
    input: &str,
    (extra, depth): (&str, u8),
    settings: &pieria_scale::Settings,
) -> Vec<f64> {
    let extra = format!("--codec h265 --format mp4 --qp 4 {extra}");
    let name = format!("{input}{extra}.mp4").replace([' ', '/'], "");
    let (out, done) = run(&name, input, &extra);
    let summary = done.unwrap();
    assert_eq!([summary.width, summary.height], settings.output);
    assert_eq!((summary.bit_depth, summary.encode_api), (depth, "cpu"));
    let limits = Limits::default();
    let mut scaler = match depth {
        10 => pieria_scale::Scaler::deep(settings, &limits),
        _ => pieria_scale::Scaler::new(settings, &limits),
    }
    .unwrap();
    let source = pictures(Path::new(&file(input)));
    let coded = pictures(&out);
    assert_eq!(coded.len(), source.len());
    let each = coded.iter().zip(&source).map(|((_, coded), (_, source))| {
        let mut scaled = Vec::new();
        scaler.picture(source, &mut scaled).unwrap();
        apart(coded, &scaled, depth)
    });
    let each = each.collect();
    let _ = std::fs::remove_file(out);
    each
}

#[test]
fn h265_pictures_are_scaled_at_either_depth_on_the_processor() {
    for (input, from, extra, size, to) in [
        (TEN, 10, "--height 72", [88, 72], 10),
        (TEN, 10, "--height 72 --depth 8", [88, 72], 8),
        (TEN, 10, "--depth 8", [176, 144], 8),
        (PYRAMID, 8, "--height 216", [264, 216], 8),
        (PYRAMID, 8, "--depth 10", [176, 144], 10),
        (PYRAMID, 8, "--depth 10 --height 72", [88, 72], 10),
        // PQ pictures stay PQ.
        (PQ, 10, "--height 72", [96, 72], 10),
    ] {
        let input_size = if input == PQ { [128, 96] } else { [176, 144] };
        let settings = pieria_scale::Settings {
            depth: from,
            ..scaling(input_size, size)
        };
        let errors = h265_errors(input, (extra, to), &settings);
        assert!(
            errors.iter().all(|&e| e < 2.0),
            "{input}: {extra}: {errors:?}"
        );
    }
}

#[test]
fn hdr_becomes_sdr_h265_on_the_processor() {
    let settings = pieria_scale::Settings {
        depth: 10,
        colour: pieria_scale::Colour::ToneMap {
            transfer: pieria_scale::Transfer::Pq,
            range: [0.005, 600.0],
            target: 203.0,
        },
        ..scaling([128, 96], [96, 72])
    };
    let errors = h265_errors(PQ, ("--height 72 --tonemap sdr", 8), &settings);
    assert!(errors.iter().all(|&e| e < 5.0), "{errors:?}");
}

#[test]
fn subtitles_are_burned_into_h265_at_either_depth() {
    let script = std::env::temp_dir().join(format!("pieria-h265-{}.srt", std::process::id()));
    std::fs::write(&script, "1\n00:00:00,200 --> 00:00:00,600\nMMMMM\nMMMMM\n").unwrap();
    for (input, depth, given, size) in [
        (PYRAMID, 8, [176, 144], [88, 72]),
        (TEN, 10, [176, 144], [176, 144]),
        (PQ, 10, [128, 96], [96, 72]),
    ] {
        let [_, height] = size;
        let extra = format!("--subtitles {} --height {height}", script.display());
        let settings = pieria_scale::Settings {
            depth,
            ..scaling(given, size)
        };
        let errors = h265_errors(input, (&extra, depth), &settings);
        let times = pictures(Path::new(&file(input)));
        assert!(errors.len() > 1 && times.len() == errors.len());
        for (error, (ns, _)) in errors.iter().zip(times) {
            let shown = (200_000_000..600_000_000).contains(&ns);
            assert!(
                (*error > 20.0) == shown && (shown || *error < 2.0),
                "{input}, {ns}: {error}"
            );
        }
    }
    let _ = std::fs::remove_file(script);
}

#[test]
fn h265_goes_with_audio_and_from_other_codecs() {
    let starts = "--starts 0,500000000 --audio 1 --qp 30 --codec h265";
    for (format, offset) in [("ts", 0), ("fmp4", 10_000)] {
        let extra = format!("{starts} --format {format} --offset-ms {offset}");
        let (dir, done) = run("h265-audio", "av-late-audio-176x144.mkv", &extra);
        let summary = done.unwrap();
        assert_eq!(summary.segments, 2);
        assert!(summary.audio_frames > 40, "{}", summary.audio_frames);
        let _ = std::fs::remove_dir_all(dir);
    }
    for (input, depth) in [
        ("mpeg2-open-gop-176x144.mkv", 8),
        ("av1-grain10-176x144.webm", 10),
    ] {
        let extra = "--starts 0 --height 72 --codec h265 --format ts";
        let (dir, done) = run("h265-from", input, extra);
        let summary = done.unwrap();
        assert_eq!((summary.width, summary.bit_depth), (88, depth), "{input}");
        assert_eq!(in_order(&segment(&dir, 0)), source_times(input));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn what_the_h265_encoder_doesnt_take_is_refused_before_anything_is_written() {
    for (input, extra, why) in [
        (PYRAMID, "--height 71", "H.265 on the processor"),
        (PYRAMID, "--scale 14x100", "H.265 on the processor"),
        (PYRAMID, "--height 16", "shrink"),
        (PYRAMID, "--qp 52", "quantiser"),
        (PYRAMID, "--bitrate 2000M", "level 6.2"),
        (PQ, "--tonemap sdr --matrix bt601", "--matrix"),
    ] {
        let extra = format!("--starts 0 --codec h265 {extra}");
        let (out, done) = run("h265-refused", input, &extra);
        let refused = done.unwrap_err();
        assert_eq!(refused.code, 4, "{extra}: {}", refused.message);
        assert!(
            refused.message.contains(why),
            "{extra}: {}",
            refused.message
        );
        assert!(!out.exists(), "{extra}");
    }
    // H.264's own limits stand as they were.
    for (extra, why) in [
        ("--height 71", "odd"),
        ("--qp 52", "settings"),
        ("--bitrate 2000M", "level"),
    ] {
        let (out, done) = run("h264-refused", PYRAMID, &format!("--starts 0 {extra}"));
        let refused = done.unwrap_err();
        assert_eq!(refused.code, 4, "{extra}: {}", refused.message);
        assert!(refused.message.contains(why), "{}", refused.message);
        assert!(!out.exists(), "{extra}");
    }
    // Other colours at 10 bits take a GPU.
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    if devices.iter().all(|d| d.kind == "cpu") {
        for extra in ["--tonemap sdr --depth 10", "--matrix bt709"] {
            let extra = format!("--starts 0 --codec h265 {extra}");
            let (out, done) = run("h265-colours", PQ, &extra);
            let refused = done.unwrap_err();
            assert_eq!(refused.code, 4, "{extra}: {}", refused.message);
            assert!(refused.message.contains("10 bits"), "{}", refused.message);
            assert!(!out.exists(), "{extra}");
        }
    }
}

#[test]
fn auto_takes_the_processor_for_h265_only_without_a_gpus_encoder() {
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    if !pieria_vaapi::render_nodes().is_empty()
        || pieria_nvenc::nvdec::present()
        || devices.iter().any(|d| !d.video.is_empty())
    {
        return;
    }
    for (input, extra, depth) in [(PYRAMID, "", 8), (TEN, "", 10), (TEN, "--device 0", 0)] {
        let out = std::env::temp_dir().join(format!("pieria-auto-h265-{}", std::process::id()));
        let flags = format!("--video 0 --starts 0 --codec h265 --height 72 {extra}");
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
        let apis = (summary.decode_api, summary.encode_api);
        assert_eq!((apis, summary.bit_depth), (("cpu", "cpu"), depth));
    }
}
