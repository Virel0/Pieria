//! `transcode --dolby-vision 5`: with everything on the processor, and each other route against that.

use pieria_core::Threads;
use pieria_dolby_vision::{Picture, Quick, Rpus, compose, to_hdr10};
use pieria_headers::nal;

use super::super::gpu_tests::file;
use super::processor::{error, pictures};
use super::*;
use crate::gpu_decode::container::tests::{frames, with_video};
use crate::gpu_decode::dovi::tests::rpu_unit;
use crate::testing::{crates, saved};

const HERE: &str = "--api cpu --encoder cpu";

/// What `transcode IN OUT --video 0 --codec h264 --format mp4 --qp 4 --dolby-vision 5 EXTRA` came
/// to, and OUT.
fn run(
    input: &OsString,
    name: &str,
    extra: &str,
) -> (std::path::PathBuf, Result<Summary, Failure>) {
    run_to("h264", input, name, extra)
}

/// [`run`] to `codec`.
fn run_to(
    codec: &str,
    input: &OsString,
    name: &str,
    extra: &str,
) -> (std::path::PathBuf, Result<Summary, Failure>) {
    let out = format!("pieria-reshaped-{name}-{}.mp4", std::process::id());
    let out = std::env::temp_dir().join(out);
    let _ = std::fs::remove_file(&out);
    let flags = format!("--video 0 --codec {codec} --format mp4 --qp 4 --dolby-vision 5");
    let mut args = vec![input.clone(), out.clone().into_os_string()];
    args.extend(
        flags
            .split_whitespace()
            .chain(extra.split_whitespace())
            .map(OsString::from),
    );
    let done = transcode(&options::options(&args).unwrap());
    (out, done)
}

/// The H.265 file `name` as profile 5, the RPU units its pictures have in the order stored, and their
/// times.
fn with_rpus(name: &str) -> (crate::testing::Saved, Vec<Vec<u8>>, Vec<i64>) {
    let (private, stored) = frames(&file(name));
    // Every picture's luma is raised by more than the one's before, in decoding order.
    let units: Vec<Vec<u8>> = (0..stored.len() as u64)
        .map(|n| rpu_unit(n / 2, 3079))
        .collect();
    let times: Vec<i64> = stored.iter().map(|s| s.0).collect();
    let with_rpus = stored
        .into_iter()
        .zip(&units)
        .map(|((time, mut data, _), unit)| {
            data.extend((unit.len() as u32).to_be_bytes());
            data.extend(unit);
            (time, data)
        });
    let input = with_video("V_MPEGH/ISO/HEVC", private, with_rpus.collect());
    (input, units, times)
}

#[test]
fn profile_5_is_tone_mapped_on_the_processor_each_picture_by_its_own_rpu() {
    let source = file("hevc-pq-128x96.mkv");
    let (input, units, times) = with_rpus("hevc-pq-128x96.mkv");
    let (out, done) = run(&input, "each", &format!("{HERE} --height 72 --tonemap sdr"));
    let summary = done.unwrap();
    assert_eq!(
        [summary.width, summary.height, summary.bit_depth.into()],
        [96, 72, 8]
    );

    let limits = Limits::default();
    let mut order: Vec<usize> = (0..times.len()).collect();
    order.sort_by_key(|&n| times[n]);
    let made = pictures(&out);
    let base = pictures(std::path::Path::new(&source));
    assert_eq!((made.len(), base.len()), (times.len(), times.len()));
    let mut errors = Vec::new();
    for (((_, made), (_, base)), n) in made.iter().zip(&base).zip(order) {
        let step = Rpus::new().next(&nal::rbsp(&units[n][2..])).unwrap();
        let mut composed = Vec::new();
        let threads = Threads::ONE;
        Quick::new(&step.composer)
            .picture(base, [128, 96], threads, &mut composed)
            .unwrap();
        let settings = pieria_scale::Settings {
            input: [128, 96],
            output: [96, 72],
            depth: 12,
            full_range: false,
            siting: [[0.0, 0.5]; 2],
            filter: pieria_scale::Filter::Bicubic,
            colour: pieria_scale::Colour::ToneMap {
                transfer: pieria_scale::Transfer::Pq,
                range: [0.005, 600.0],
                target: 203.0,
            },
        };
        let mut scaler = pieria_scale::Scaler::new(&settings, &limits).unwrap();
        let parts = step.conversion.parts();
        let coding = pieria_scale::Coding {
            zeros: [0.0; 3],
            signals: parts.ycc,
            light: parts.lms_to_rgb,
        };
        scaler.code(&coding).unwrap();
        let mut exact = Vec::new();
        scaler.picture(&composed, &mut exact).unwrap();
        errors.push(error(made, &exact));
    }
    // Beside another picture's RPU, or none, they would be hundreds off.
    assert!(errors.iter().all(|&e| e < 2.0), "{errors:?}");
    let _ = std::fs::remove_file(out);
}

#[test]
fn profile_5s_record_doesnt_stop_it_and_what_isnt_tone_mapped_is_refused() {
    let mut data =
        std::fs::read(crates().join("pieria-remux/tests/files/dolby-vision-81.mp4")).unwrap();
    let at = data
        .windows(4)
        .position(|w| w == b"dvvC" || w == b"dvcC")
        .unwrap()
        + 4;
    let level = ((data[at + 2] & 1) << 5) | (data[at + 3] >> 3);
    data[at + 2] = (5 << 1) | (level >> 5);
    data[at + 4] &= 0x0F;
    let p5 = saved("p5-transcode.mp4", &data);
    // Its RPUs stay profile 8.1's, which are read and refused.
    let (_, done) = run(&p5, "record", &format!("{HERE} --tonemap sdr"));
    let failure = done.unwrap_err();
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("a Dolby Vision RPU"),
        "{}",
        failure.message
    );
    let (_, done) = run(&p5, "record", HERE);
    assert_eq!(done.unwrap_err().code, 4);
}

#[test]
fn pictures_without_an_rpu_say_so() {
    let (_, done) = run(
        &file("hevc-main10-176x144.mkv"),
        "without",
        &format!("{HERE} --tonemap sdr"),
    );
    let refused = done.unwrap_err();
    assert_eq!(refused.code, 4);
    assert_eq!(refused.message, "a picture without a Dolby Vision RPU");
}

/// The processor's decoder doesn't say which pictures it never puts out, whose RPUs must go all the
/// same: here those that come before the first key picture.
#[test]
fn rpus_of_more_pictures_than_may_wait_that_never_come_out_dont_stop_it() {
    let (private, stored) = frames(&file("hevc-main10-176x144.mkv"));
    let skipped = stored.iter().filter(|s| !s.2).cycle().take(80);
    let mut units = Vec::new();
    for (n, (_, data, _)) in skipped.chain(&stored).enumerate() {
        let rpu = rpu_unit(0, 3079);
        let length = (rpu.len() as u32).to_be_bytes();
        units.push((n as i64 * 40, [data, &length[..], &rpu].concat()));
    }
    let input = with_video("V_MPEGH/ISO/HEVC", private, units);
    let (out, done) = run(&input, "skipped", &format!("{HERE} --tonemap sdr"));
    done.unwrap();
    assert_eq!(pictures(&out).len(), stored.len());
    let _ = std::fs::remove_file(out);
}

#[test]
#[ignore = "needs a GPU that decodes H.265 Main 10 through Vulkan Video and encodes H.264"]
fn a_gpu_makes_the_processors_pictures_of_profile_5() {
    let (input, ..) = with_rpus("hevc-main10-176x144.mkv");
    let (here, done) = run(&input, "here", &format!("{HERE} --tonemap sdr"));
    done.unwrap();
    let (there, done) = run(&input, "there", "--api vulkan --tonemap sdr");
    assert_eq!(done.unwrap().decode_api, "vulkan");
    let [here, there] = [here, there].map(|out| {
        let made = pictures(&out);
        let _ = std::fs::remove_file(out);
        made
    });
    assert_eq!(here.len(), there.len());
    for ((ns, here), (at, there)) in here.iter().zip(&there) {
        assert_eq!(ns, at);
        let error = error(here, there);
        assert!(error < 4.0, "{ns}: {error}");
    }
}

/// The samples of P010 pictures, each of 10 bits.
fn ten_bits(picture: &[u8]) -> Vec<u16> {
    let (samples, _) = picture.as_chunks::<2>();
    samples
        .iter()
        .map(|s| u16::from_le_bytes(*s) >> 6)
        .collect()
}

/// What the reference makes of `base`, a base layer's picture as P010 of `size`, by `rpu`: HDR10's
/// samples, chroma in pairs.
fn reference(base: &[u8], size: [u32; 2], rpu: &[u8]) -> Vec<u16> {
    let limits = Limits::default();
    let step = Rpus::new().next(&nal::rbsp(&rpu[2..])).unwrap();
    let base = ten_bits(base);
    let (luma, chroma) = base.split_at((size[0] * size[1]) as usize);
    let of = |first| chroma.iter().skip(first).step_by(2).copied().collect();
    let planes = [luma.to_vec(), of(0), of(1)];
    let composed = compose(&step.composer, &Picture { size, planes }, &limits).unwrap();
    let hdr10 = to_hdr10(&step.conversion, &composed, &limits).unwrap();
    let [y, cb, cr] = hdr10.planes;
    let pairs = cb.into_iter().zip(cr).flat_map(|(cb, cr)| [cb, cr]);
    y.into_iter().chain(pairs).collect()
}

/// HDR10 `samples` of `size` tone-mapped as the picture shader does, mastered at `rpu_unit`'s 1,000
/// cd/m2.
fn toned(samples: &[u16], size: [u32; 2]) -> Vec<u16> {
    let settings = pieria_scale::Settings {
        input: size,
        output: size,
        depth: 10,
        full_range: false,
        siting: [[0.0, 0.5]; 2],
        filter: pieria_scale::Filter::Bicubic,
        colour: pieria_scale::Colour::ToneMap {
            transfer: pieria_scale::Transfer::Pq,
            range: [0.0, 1000.0],
            target: 203.0,
        },
    };
    let picture: Vec<u8> = samples
        .iter()
        .flat_map(|s| (s << 6).to_le_bytes())
        .collect();
    let mut scaler = pieria_scale::Scaler::new(&settings, &Limits::default()).unwrap();
    let mut out = Vec::new();
    scaler.picture(&picture, &mut out).unwrap();
    out.into_iter().map(u16::from).collect()
}

/// The mean of how far apart the samples of two pictures are, and the furthest.
fn apart(a: &[u16], b: &[u16]) -> (f64, u16) {
    assert_eq!(a.len(), b.len());
    let apart = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    let sum: u64 = apart().map(u64::from).sum();
    (sum as f64 / a.len() as f64, apart().max().unwrap_or(0))
}

/// What the file at `path` says of its video: its colours, and the mastering display of its stream.
fn says(path: &std::path::Path) -> (Option<pieria_probe::Colour>, Option<[u64; 2]>) {
    let limits = Limits::default();
    let source = crate::open(&path.as_os_str().to_owned()).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = Read::open(&source, &report.container, &limits).unwrap();
    let (stream, _) = video_stream(&report, 0).unwrap();
    let Details::Video(details) = &stream.details else {
        panic!("no video");
    };
    let file = read.file();
    let elementary = pieria_remux::Elementary::read(&source, &file, stream, &limits).unwrap();
    let tracks = Tracks {
        video: stream.id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (25, 1),
        audio_samples: None,
    };
    let mut units = elementary.config().to_vec();
    pieria_remux::each_packet(&source, &file, &tracks, None, &limits, |packet| {
        units.extend(
            elementary
                .units(&packet.data)
                .unwrap()
                .iter()
                .map(|u| u.to_vec()),
        );
        Ok(std::ops::ControlFlow::Break(()))
    })
    .unwrap();
    let display = units
        .iter()
        .filter(|u| u[0] >> 1 == 39)
        .find_map(|u| pieria_headers::hdr::sei_light(&u[2..]).mastering);
    let light = display.map(|m| [m.max_luminance, m.min_luminance]);
    (details.colour, light)
}

/// HDR10 on the processor is what the reference makes of each picture, but for what coding it costs,
/// and the stream says it is HDR10 whatever its base layer said.
#[test]
fn profile_5_becomes_hdr10_on_the_processor() {
    let source = file("hevc-main10-176x144.mkv");
    let (input, units, times) = with_rpus("hevc-main10-176x144.mkv");
    let (out, done) = run_to("h265", &input, "hdr10", HERE);
    let summary = done.unwrap();
    assert_eq!(
        (summary.decode_api, summary.encode_api, summary.bit_depth),
        ("cpu", "cpu", 10)
    );
    let (colour, display) = says(&out);
    let codes = colour.map(|c| [c.primaries, c.transfer, c.matrix]);
    assert_eq!(codes, Some([9, 16, 9]));
    assert_eq!(colour.and_then(|c| c.full_range), Some(false));
    // The RPUs' 3079 of 4095 in PQ is 1,000 cd/m2, and 0 is black.
    let [peak, black] = display.unwrap();
    assert!(peak.abs_diff(10_000_000) < 30_000, "{peak}");
    assert_eq!(black, 0);

    let mut order: Vec<usize> = (0..times.len()).collect();
    order.sort_by_key(|&n| times[n]);
    let (made, base) = (pictures(&out), pictures(std::path::Path::new(&source)));
    assert_eq!((made.len(), base.len()), (times.len(), times.len()));
    for (((_, made), (_, base)), n) in made.iter().zip(&base).zip(order) {
        let exact = reference(base, [176, 144], &units[n]);
        let (mean, _) = apart(&ten_bits(made), &exact);
        // Another picture's RPU would put them tens of steps off.
        assert!(mean < 1.5, "{n}: {mean}");
    }
    let _ = std::fs::remove_file(out);
}

/// Each of `routes`, whose pass is a GPU's, makes the reference's pictures of profile 5, as SDR in
/// H.264 and as HDR10 in H.265, decoded through the interface named beside it. The processor's own
/// pass isn't what they are held to: it goes from the scaled samples to light without HDR10's 10 bits
/// in between, which is far off beside sharp edges of colours BT.709 doesn't have.
fn make_the_references_pictures(routes: &[(&str, &str)]) {
    let (name, size) = ("hevc-main10-176x144.mkv", [176, 144]);
    let (input, units, times) = with_rpus(name);
    let mut order: Vec<usize> = (0..times.len()).collect();
    order.sort_by_key(|&n| times[n]);
    let base = pictures(std::path::Path::new(&file(name)));
    let hdr10 = base.iter().zip(order);
    let hdr10: Vec<_> = hdr10
        .map(|((_, base), n)| reference(base, size, &units[n]))
        .collect();
    for (codec, extra, transfer) in [("h264", "--tonemap sdr", 1), ("h265", "", 16)] {
        for (flags, api) in routes {
            let (out, done) = run_to(codec, &input, "route", &format!("{flags} {extra}"));
            let summary = done.unwrap_or_else(|f| panic!("{flags} {codec}: {}", f.message));
            assert_eq!(summary.decode_api, *api, "{flags} {codec}");
            let made = pictures(&out);
            assert_eq!(made.len(), hdr10.len());
            let colour = says(&out).0.map(|c| c.transfer);
            let _ = std::fs::remove_file(out);
            assert_eq!(colour, Some(transfer), "{flags} {codec}");
            for (n, ((_, made), hdr10)) in made.iter().zip(&hdr10).enumerate() {
                let (made, exact) = match codec {
                    "h264" => (
                        made.iter().map(|&s| u16::from(s)).collect(),
                        toned(hdr10, size),
                    ),
                    _ => (ten_bits(made), hdr10.clone()),
                };
                let (mean, furthest) = apart(&made, &exact);
                eprintln!("{flags} {codec}, {n}: {mean}, {furthest}");
                assert!(mean < 1.5, "{flags} {codec}, {n}: {mean}, {furthest}");
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU that decodes H.265 Main 10 through Vulkan Video and encodes H.264 and H.265"]
fn vulkan_video_makes_the_references_pictures_of_profile_5() {
    make_the_references_pictures(&[
        ("--api vulkan --encoder auto", "vulkan"),
        ("--api vulkan --encoder cpu", "vulkan"),
        ("--api auto --encoder auto", "vulkan"),
    ]);
}

#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265 Main 10 and encodes H.264 and H.265, whose \
            Vulkan driver runs compute shaders and doesn't decode H.265"]
fn vaapi_and_a_vulkan_device_make_the_references_pictures_of_profile_5() {
    make_the_references_pictures(&[
        ("--api vaapi --encoder vaapi", "vaapi"),
        ("--api vaapi --encoder auto", "vaapi"),
        ("--api vaapi --encoder cpu", "vaapi"),
        ("--api cpu --encoder vaapi", "cpu"),
        ("--api auto --encoder auto", "vaapi"),
    ]);
}

/// Without a Vulkan device the processor does the pass, for VA-API on both sides of it.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265 Main 10 and encodes H.264 and H.265, and no \
            Vulkan device (VK_DRIVER_FILES=/nonexistent)"]
fn vaapi_alone_makes_the_processors_pictures_of_profile_5() {
    let devices = pieria_gpu::capabilities(&Limits::default()).devices;
    assert!(devices.is_empty(), "a Vulkan device");
    let (input, ..) = with_rpus("hevc-main10-176x144.mkv");
    for (codec, extra) in [("h264", "--tonemap sdr"), ("h265", "")] {
        let made = |flags: &str| {
            let (out, done) = run_to(codec, &input, "alone", &format!("{flags} {extra}"));
            let summary = done.unwrap_or_else(|f| panic!("{flags} {codec}: {}", f.message));
            let pictures = pictures(&out);
            let _ = std::fs::remove_file(out);
            let samples = pictures.into_iter().map(|(_, p)| match codec {
                "h264" => p.into_iter().map(u16::from).collect(),
                _ => ten_bits(&p),
            });
            let samples: Vec<Vec<u16>> = samples.collect();
            ((summary.decode_api, summary.encode_api), samples)
        };
        let (_, here) = made(HERE);
        for flags in ["--api auto --encoder auto", "--api vaapi --encoder vaapi"] {
            let (apis, there) = made(flags);
            assert_eq!(apis, ("vaapi", "vaapi"), "{flags} {codec}");
            assert_eq!(here.len(), there.len());
            for (n, (here, there)) in here.iter().zip(&there).enumerate() {
                let (mean, furthest) = apart(here, there);
                eprintln!("{flags} {codec}, {n}: {mean}, {furthest}");
                assert!(mean < 1.5, "{flags} {codec}, {n}: {mean}, {furthest}");
            }
        }
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU with NVDEC, NVENC and a Vulkan driver that decodes H.265 Main 10"]
fn nvdec_and_a_vulkan_device_make_the_references_pictures_of_profile_5() {
    make_the_references_pictures(&[
        ("--api nvdec --encoder nvenc", "nvdec"),
        ("--api nvdec --encoder cpu", "nvdec"),
        ("--api cpu --encoder nvenc", "cpu"),
        ("--api vulkan --encoder nvenc", "vulkan"),
        ("--api auto --encoder nvenc", "vulkan"),
    ]);
}
