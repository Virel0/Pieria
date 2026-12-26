//! `transcode` with everything on the processor: `--api cpu --encoder cpu`.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use super::super::gpu_tests::{file, source_times};
use super::*;

const PYRAMID: &str = "h264-pyramid-176x144.mkv";
const STARTS: &str = "--starts 0,400000000,700000000";

/// What `transcode FILE OUT --video 0 --codec h264 --api cpu --encoder cpu EXTRA` came to, and
/// OUT, not there before.
fn run(name: &str, input: &str, extra: &str) -> (PathBuf, Result<Summary, Failure>) {
    let folder = format!("pieria-processor-{name}-{}", std::process::id());
    let out = std::env::temp_dir().join(folder);
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_file(&out);
    let flags = format!("--video 0 --codec h264 --api cpu --encoder cpu {extra}");
    let mut args = vec![file(input), out.clone().into_os_string()];
    args.extend(flags.split_whitespace().map(OsString::from));
    let done = transcode(&options::options(&args).unwrap());
    (out, done)
}

/// One picture of a segment: when it's shown and decoded, in 90 kHz ticks, and its units.
#[derive(Debug, PartialEq)]
struct Coded {
    shown: i64,
    decoded: i64,
    units: Vec<Vec<u8>>,
}

impl Coded {
    fn has(&self, kind: u8) -> bool {
        self.units.iter().any(|u| u[0] & 0x1F == kind)
    }
}

/// The pictures of `seg{n}.ts` in `dir`, as stored.
fn segment(dir: &Path, n: usize) -> Vec<Coded> {
    let limits = Limits::default();
    let data = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
    let ts = pieria_ts::read(&data, &limits).unwrap();
    let mut out = Vec::new();
    pieria_ts::each_payload(&data, &ts, 0x100, &limits, |p| {
        let units = pieria_headers::nal::annex_b(&p.data);
        let shown = p.pts.unwrap() as i64 - 126_000;
        out.push(Coded {
            shown,
            decoded: p.dts.map_or(shown, |d| d as i64 - 126_000),
            units: units.iter().map(|u| u.to_vec()).collect(),
        });
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// How many pictures `segment` decodes to on its own, with nothing missing.
fn decodes_alone(segment: &[Coded]) -> usize {
    let mut decoder = pieria_h264::Decoder::new(&Limits::default());
    let mut pictures = 0;
    let mut sink = |_: &pieria_h264::Frame<'_>| {
        pictures += 1;
        Ok(())
    };
    for unit in segment.iter().flat_map(|p| &p.units) {
        decoder.push(unit, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    let lost = stats.missing_references + stats.skipped_slices + stats.dropped_pictures;
    assert_eq!(lost, 0);
    pictures
}

/// The times of `pictures`, in the order shown.
fn in_order(pictures: &[Coded]) -> Vec<i64> {
    let mut shown: Vec<i64> = pictures.iter().map(|p| p.shown).collect();
    shown.sort_unstable();
    shown
}

#[test]
fn segments_start_at_key_pictures_no_other_picture_reaches_across() {
    let times = source_times(PYRAMID);
    for rate in [
        "--qp 30",
        "--bitrate 300k --rate-control cbr",
        "--bitrate 300k",
    ] {
        let (dir, done) = run("ts", PYRAMID, &format!("{STARTS} {rate}"));
        let summary = done.unwrap();
        let apis = (summary.decode_api, summary.encode_api, &*summary.encoder);
        assert_eq!(apis, ("cpu", "cpu", "processor"));
        assert_eq!((summary.segments, summary.pictures), (3, 24));
        let segments = [0, 1, 2].map(|n| segment(&dir, n));
        for (n, s) in segments.iter().enumerate() {
            assert!(s[0].has(5) && s[0].has(7) && s[0].has(8), "segment {n}");
            assert_eq!(decodes_alone(s), s.len(), "segment {n}");
        }
        // Each holds what is shown from its start up to the next one's, though coded in another
        // order.
        let shown: Vec<Vec<i64>> = segments.iter().map(|s| in_order(s)).collect();
        let at = |ms: i64| times.iter().position(|&t| t >= ms * 90).unwrap();
        let want = [
            times[..at(400)].to_vec(),
            times[at(400)..at(700)].to_vec(),
            times[at(700)..].to_vec(),
        ];
        assert_eq!(shown, want);
        let coded: Vec<&Coded> = segments.iter().flatten().collect();
        assert!(coded.windows(2).any(|w| w[1].shown < w[0].shown));
        assert!(coded.windows(2).all(|w| w[0].decoded < w[1].decoded));
        assert!(coded.iter().all(|p| p.decoded <= p.shown));

        // A later run makes the same cuts at the same times, with the same parameter sets, so
        // that its segments play after the first run's; its bits may differ.
        let from = format!("{STARTS} {rate} --from 1");
        let (later, done) = run("later", PYRAMID, &from);
        assert_eq!(done.unwrap().segments, 2);
        for (n, was) in segments.iter().enumerate().skip(1) {
            let now = segment(&later, n);
            let placed = |s: &[Coded]| -> Vec<(i64, i64)> {
                s.iter().map(|p| (p.shown, p.decoded)).collect()
            };
            assert_eq!(placed(&now), placed(was), "segment {n}");
            let sets = |s: &[Coded]| {
                let mut units = s[0].units.clone();
                units.retain(|u| matches!(u[0] & 0x1F, 7 | 8));
                units
            };
            assert_eq!(sets(&now), sets(was));
        }
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(later);
    }
}

/// The pictures of the file at `path`, H.264, as `transcode` decodes them: their times in
/// nanoseconds, and their bytes.
pub(super) fn pictures(path: &Path) -> Vec<(i64, Vec<u8>)> {
    let mut got = Vec::new();
    let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| got.push((ns, f.data.to_vec()));
    let (_, ended) = decoded_through(Api::Cpu, (path, None), None, &mut out);
    assert_eq!(ended, Ok(got.len() as u64));
    got
}

/// The mean square of the differences between two pictures' samples.
pub(super) fn error(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let squares = a
        .iter()
        .zip(b)
        .map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2));
    squares.sum::<f64>() / a.len() as f64
}

/// What `pieria-scale` makes of 8-bit narrow-range pictures of `input` with chroma at H.273's
/// type 0, scaled to `output`.
fn scaling(input: [u32; 2], output: [u32; 2]) -> pieria_scale::Settings {
    pieria_scale::Settings {
        input,
        output,
        depth: 8,
        full_range: false,
        siting: [[0.0, 0.5]; 2],
        filter: pieria_scale::Filter::Bicubic,
        colour: pieria_scale::Colour::Keep,
    }
}

/// How far the pictures `transcode` of `input` with `extra` puts out are from those `pieria-scale`
/// makes of the source's as `settings` say: each one's mean square error.
fn errors(input: &str, extra: &str, settings: &pieria_scale::Settings) -> Vec<f64> {
    let extra = format!("--format mp4 --qp 4 {extra}");
    let [w, h] = settings.output;
    let name = format!("{input}{extra}.mp4").replace([' ', '/'], "");
    let (out, done) = run(&name, input, &extra);
    let summary = done.unwrap();
    assert_eq!([summary.width, summary.height], [w, h]);
    assert_eq!((summary.bit_depth, summary.encode_api), (8, "cpu"));
    let mut scaler = pieria_scale::Scaler::new(settings, &Limits::default()).unwrap();
    let source = pictures(Path::new(&file(input)));
    let coded = pictures(&out);
    assert_eq!(coded.len(), source.len());
    let each = coded.iter().zip(&source).map(|((_, coded), (_, source))| {
        let mut scaled = Vec::new();
        scaler.picture(source, &mut scaled).unwrap();
        error(coded, &scaled)
    });
    let each = each.collect();
    let _ = std::fs::remove_file(out);
    each
}

/// Checks that none of [`errors`] reaches `most`.
fn comes_out_as(input: &str, extra: &str, settings: &pieria_scale::Settings, most: f64) {
    let errors = errors(input, extra, settings);
    assert!(
        errors.iter().all(|&e| e < most),
        "{input}: {extra}: {errors:?}"
    );
}

#[test]
fn pictures_are_scaled_and_made_8_bits_on_the_processor() {
    for (input, depth, extra, size) in [
        ("hevc-main10-176x144.mkv", 10, "", [176, 144]),
        ("hevc-main10-176x144.mkv", 10, "--height 72", [88, 72]),
        (PYRAMID, 8, "--scale 120x90 --filter bilinear", [120, 90]),
        (PYRAMID, 8, "--height 216", [264, 216]),
    ] {
        let settings = pieria_scale::Settings {
            depth,
            filter: match extra.contains("bilinear") {
                true => pieria_scale::Filter::Bilinear,
                false => pieria_scale::Filter::Bicubic,
            },
            ..scaling([176, 144], size)
        };
        comes_out_as(input, extra, &settings, 1.0);
    }
}

#[test]
fn the_matrix_is_changed_on_the_processor() {
    // The source names none, so its height says BT.601.
    let matrix = |kr, kb| pieria_scale::Matrix { kr, kb };
    let settings = pieria_scale::Settings {
        colour: pieria_scale::Colour::Matrix {
            from: matrix(0.299, 0.114),
            to: matrix(0.2126, 0.0722),
        },
        ..scaling([176, 144], [88, 72])
    };
    comes_out_as(PYRAMID, "--height 72 --matrix bt709", &settings, 1.0);
}

#[test]
fn hdr_is_tone_mapped_on_the_processor_by_the_light_the_stream_says() {
    use pieria_scale::Transfer::{Hlg, Pq};
    let hdr = |transfer, range, target, output| pieria_scale::Settings {
        depth: 10,
        colour: pieria_scale::Colour::ToneMap {
            transfer,
            range,
            target,
        },
        ..scaling([128, 96], output)
    };
    // Its MaxCLL is 600 cd/m2, and its mastering display's black 0.005.
    let pq = hdr(Pq, [0.005, 600.0], 203.0, [96, 72]);
    let hlg = hdr(Hlg, [0.0, 1000.0], 100.0, [128, 96]);
    for (input, extra, settings) in [
        ("hevc-pq-128x96.mkv", "--height 72 --tonemap sdr", pq),
        ("hevc-hlg-128x96.mkv", "--tonemap 100", hlg),
    ] {
        // The first picture can't take the bits to come this close; made for 1,000 cd/m2 instead of
        // 600, the others would be 2 to 4 off.
        let mut errors = errors(input, extra, &settings);
        errors.sort_by(f64::total_cmp);
        assert!(errors[errors.len() / 2] < 0.6, "{input}: {errors:?}");
    }
}

#[test]
fn subtitles_are_burned_in_on_the_processor() {
    let script = std::env::temp_dir().join(format!("pieria-burned-{}.srt", std::process::id()));
    std::fs::write(&script, "1\n00:00:00,200 --> 00:00:00,600\nMMMMM\nMMMMM\n").unwrap();
    // At the size decoded, and at half of it.
    for (extra, size) in [("", [176, 144]), ("--height 72", [88, 72])] {
        let extra = format!("--subtitles {} {extra}", script.display());
        // The source's pictures without them are only what was coded where none is shown.
        let errors = errors(PYRAMID, &extra, &scaling([176, 144], size));
        let times = pictures(Path::new(&file(PYRAMID)));
        assert_eq!(times.len(), errors.len());
        for (error, (ns, _)) in errors.iter().zip(times) {
            let shown = (200_000_000..600_000_000).contains(&ns);
            assert!(
                (*error > 50.0) == shown && (shown || *error < 1.0),
                "{ns}: {error}"
            );
        }
    }
    let _ = std::fs::remove_file(script);
}

#[test]
fn pictures_of_an_odd_size_are_scaled_to_the_even_one_below() {
    // H.264 lets a key picture this small take too few bits to come closer; without its last row and
    // column instead, it would be 378 off.
    let settings = scaling([49, 37], [48, 36]);
    comes_out_as("mpeg2-odd-49x37.mkv", "", &settings, 20.0);
}

#[test]
fn the_pixels_shape_makes_up_for_another_shape_of_picture() {
    let (dir, done) = run("shape", PYRAMID, "--starts 0 --scale 120x90");
    done.unwrap();
    let first = &segment(&dir, 0)[0];
    let sps = first.units.iter().find(|u| u[0] & 0x1F == 7).unwrap();
    let sps = pieria_headers::h264::parse_sps(sps).unwrap();
    // 176 by 144 is 11:9, 120 by 90 4:3.
    assert_eq!(sps.sample_aspect_ratio, Some((11, 12)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn every_kind_of_file_shows_each_picture_at_its_time() {
    let times = source_times(PYRAMID);
    let near = |got: &[(i64, Vec<u8>)], from: i64| {
        let got: Vec<i64> = got.iter().map(|p| hls::ticks(p.0, 90_000)).collect();
        assert_eq!(got.len(), times.len());
        for (got, want) in got.iter().zip(&times) {
            // A millisecond is Matroska's own step.
            assert!((got - want - from).abs() <= 90, "{got} for {want}");
        }
    };
    // Whole files, their edit list or blocks as they stand.
    for format in ["mp4", "mkv"] {
        let (out, done) = run(format, PYRAMID, &format!("--qp 30 --format {format}"));
        assert_eq!(done.unwrap().pictures, 24);
        near(&pictures(&out), 0);
        let _ = std::fs::remove_file(out);
    }
    // MPEG-TS segments one after another, 1.4 s on.
    let (dir, done) = run("joined", PYRAMID, &format!("{STARTS} --qp 30"));
    done.unwrap();
    let joined = |names: [&str; 4]| -> Vec<u8> {
        let read = |name: &&str| std::fs::read(dir.join(name)).unwrap_or_default();
        names.iter().flat_map(read).collect()
    };
    let ts = joined(["", "seg0.ts", "seg1.ts", "seg2.ts"]);
    let ts = crate::testing::saved("processor-joined.ts", &ts);
    near(&pictures(Path::new(&*ts)), 126_000);
    // fMP4's, each decoded at the times shown in order, two pictures and a millisecond sooner.
    let extra = format!("{STARTS} --qp 30 --format fmp4 --offset-ms 1000");
    let (dir, done) = run("fmp4", PYRAMID, &extra);
    done.unwrap();
    let (decoded, mut shown): (Vec<i64>, Vec<i64>) = fragments(&dir, 0..3).into_iter().unzip();
    let times = times.iter().map(|t| t + 90_000);
    let sooner = times.clone().map(|t| t - 2 * 3_750 - 90);
    assert!(
        decoded
            .iter()
            .zip(sooner)
            .all(|(at, t)| at.abs_diff(t) <= 1)
    );
    assert!(shown.windows(2).any(|w| w[1] < w[0]));
    shown.sort_unstable();
    assert!(shown.into_iter().eq(times));
    let _ = std::fs::remove_dir_all(dir);
}

/// When the pictures of `segments` in `dir`, fMP4, are decoded and shown, in 90 kHz ticks, as they
/// are stored: joined after their init segment, as a player takes them.
fn fragments(dir: &Path, segments: std::ops::Range<usize>) -> Vec<(i64, i64)> {
    let mut whole = std::fs::read(dir.join("init.mp4")).unwrap();
    for n in segments {
        whole.extend(std::fs::read(dir.join(format!("seg{n}.m4s"))).unwrap());
    }
    let limits = Limits::default();
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    // No edit list moves them.
    assert!(movie.tracks.iter().all(|t| t.edits.is_empty()));
    let mut out = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[1], None, &limits, |s| {
        out.push((s.sample.decode_time as i64, s.sample.presentation_time));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn uneven_pictures_keep_their_times_and_are_decoded_in_turn_whatever_a_run_starts_with() {
    const UNEVEN: &str = "h264-uneven-64x48.mkv";
    let times = source_times(UNEVEN);
    for (format, offset) in [("ts", 0), ("fmp4", 0), ("fmp4", 30), ("fmp4", 10_000)] {
        let extra = format!("--starts 0,1000000000 --qp 30 --format {format} --offset-ms {offset}");
        let placed = |from: usize| {
            let (dir, done) = run("uneven", UNEVEN, &format!("{extra} --from {from}"));
            assert_eq!(done.unwrap().segments, 2 - from as u64);
            let placed: Vec<(i64, i64)> = match format {
                "ts" => (from..2)
                    .flat_map(|n| segment(&dir, n))
                    .map(|p| (p.decoded, p.shown))
                    .collect(),
                _ => fragments(&dir, from..2),
            };
            let _ = std::fs::remove_dir_all(dir);
            placed
        };
        let full = placed(0);
        assert!(
            full.windows(2).all(|w| w[0].0 < w[1].0),
            "{extra}: {full:?}"
        );
        assert!(
            full.iter().all(|(decoded, shown)| decoded <= shown),
            "{extra}: {full:?}"
        );
        let mut shown: Vec<i64> = full.iter().map(|p| p.1 - offset * 90).collect();
        assert!(shown.windows(2).any(|w| w[1] < w[0]));
        shown.sort_unstable();
        assert_eq!(shown, times);
        assert_eq!(placed(1), full[30..], "{extra}");
    }
}

#[test]
fn audio_goes_with_the_processors_pictures() {
    let starts = "--starts 0,500000000 --audio 1 --qp 30";
    for (format, offset) in [("ts", 0), ("fmp4", 10_000)] {
        let extra = format!("{starts} --format {format} --offset-ms {offset}");
        let (dir, done) = run("audio", "av-late-audio-176x144.mkv", &extra);
        let summary = done.unwrap();
        assert_eq!(summary.segments, 2);
        assert!(summary.audio_frames > 40, "{}", summary.audio_frames);
        if format == "ts" {
            let coded = [0, 1].map(|n| segment(&dir, n));
            let shown: Vec<i64> = coded.iter().flat_map(|s| in_order(s)).collect();
            assert_eq!(shown, source_times("av-late-audio-176x144.mkv"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn mpeg2_and_other_sizes_need_no_gpu() {
    let (dir, done) = run(
        "mpeg2",
        "mpeg2-open-gop-176x144.mkv",
        "--starts 0 --height 72",
    );
    let summary = done.unwrap();
    assert_eq!((summary.width, summary.pictures), (88, 24));
    let coded = segment(&dir, 0);
    assert_eq!(in_order(&coded), source_times("mpeg2-open-gop-176x144.mkv"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn what_the_processor_doesnt_encode_is_refused_before_anything_is_written() {
    for (extra, why) in [
        ("--codec h265", "8 bits"),
        ("--codec h265 --depth 10", "8 bits"),
        ("--height 71", "odd"),
        ("--height 16", "shrink"),
        ("--qp 52", "settings"),
        ("--bitrate 2000M", "level"),
    ] {
        let (out, done) = run("refused", PYRAMID, &format!("--starts 0 {extra}"));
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
fn auto_takes_the_processor_only_without_a_gpus_encoder() {
    let run = |codec: &str| {
        let out = std::env::temp_dir().join(format!("pieria-auto-{}", std::process::id()));
        let flags = format!("--video 0 --starts 0 --codec {codec} --height 72");
        let mut args = vec![file(PYRAMID), out.clone().into_os_string()];
        args.extend(flags.split_whitespace().map(OsString::from));
        let done = transcode(&options::options(&args).unwrap());
        let _ = std::fs::remove_dir_all(out);
        done
    };
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    let gpu = !pieria_vaapi::render_nodes().is_empty()
        || pieria_nvenc::nvdec::present()
        || devices.iter().any(|d| !d.video.is_empty());
    // With one, whether it encodes is for the tests that ask for a GPU.
    if gpu {
        return;
    }
    let summary = run("h264").unwrap();
    let apis = (summary.decode_api, summary.encode_api);
    assert_eq!((apis, summary.height), (("cpu", "cpu"), 72));
    assert_eq!(run("h265").unwrap_err().code, 4);
}
