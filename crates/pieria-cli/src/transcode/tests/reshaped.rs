//! `transcode --dolby-vision 5` with everything on the processor.

use pieria_core::Threads;
use pieria_dolby_vision::{Quick, Rpus};
use pieria_headers::nal;

use super::super::gpu_tests::file;
use super::processor::{error, pictures};
use super::*;
use crate::gpu_decode::container::tests::{frames, with_video};
use crate::gpu_decode::dovi::tests::rpu_unit;
use crate::testing::{crates, saved};

/// What `transcode IN OUT --video 0 --codec h264 --format mp4 --qp 4 --api cpu --encoder cpu
/// --dolby-vision 5 EXTRA` came to, and OUT.
fn run(
    input: &OsString,
    name: &str,
    extra: &str,
) -> (std::path::PathBuf, Result<Summary, Failure>) {
    let out = format!("pieria-reshaped-{name}-{}.mp4", std::process::id());
    let out = std::env::temp_dir().join(out);
    let _ = std::fs::remove_file(&out);
    let flags = "--video 0 --codec h264 --format mp4 --qp 4 --api cpu --encoder cpu \
                 --dolby-vision 5";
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

#[test]
fn profile_5_is_tone_mapped_on_the_processor_each_picture_by_its_own_rpu() {
    let source = file("hevc-pq-128x96.mkv");
    let (private, stored) = frames(&source);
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
    let (out, done) = run(&input, "each", "--height 72 --tonemap sdr");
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
            .picture(base, [128, 96], threads, &limits, &mut composed)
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
    let (_, done) = run(&p5, "record", "--tonemap sdr");
    let failure = done.unwrap_err();
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("a Dolby Vision RPU"),
        "{}",
        failure.message
    );
    let (_, done) = run(&p5, "record", "");
    assert_eq!(done.unwrap_err().code, 4);
}
