//! `transcode` of VP9 no GPU here decodes, on the processor.

use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::gpu_decode::process::Wanted;
use crate::gpu_decode::vp9_choice::{self, Route};
use crate::transcode::gpu_tests::{file, source_times};

/// Whether a GPU here decodes VP9 as `auto` would have it: these tests are of machines where none
/// does.
fn on_a_gpu() -> bool {
    vp9_choice::here(&Limits::default()).is_some()
}

/// What `transcode FILE OUT --video 0 --codec h264 --encoder cpu EXTRA` came to with no `--api`,
/// and OUT, not there before.
fn run(input: &str, extra: &str) -> (std::path::PathBuf, Result<Summary, Failure>) {
    let name = format!("pieria-vp9-{}-{input}{extra}", std::process::id());
    let out = std::env::temp_dir().join(name.replace([' ', '/'], ""));
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_file(&out);
    let flags = format!("--video 0 --codec h264 --encoder cpu {extra}");
    let mut args = vec![file(input), out.clone().into_os_string()];
    args.extend(flags.split_whitespace().map(OsString::from));
    let done = transcode(&options::options(&args).unwrap());
    (out, done)
}

#[test]
fn goes_to_the_processor_where_no_gpu_decodes_it_or_does_what_is_asked() {
    let plain = Wanted::default();
    let small = Wanted {
        scale: Some([128, 72]),
        ..Wanted::default()
    };
    // Of two render nodes, the second one's driver resizes pictures.
    let resizes = |node| node == 1;
    for (here, unprocessed, processed) in [
        (Some(Route::Vulkan(1)), Api::Auto, Api::Vulkan),
        (Some(Route::Vaapi(0)), Api::Auto, Api::Cpu),
        (Some(Route::Vaapi(1)), Api::Auto, Api::Vaapi),
        (None, Api::Cpu, Api::Cpu),
    ] {
        let api = |processing| setup::vp9_api(processing, here, &resizes);
        assert_eq!(
            (api(&plain), api(&small)),
            (unprocessed, processed),
            "{here:?}"
        );
    }
}

#[test]
fn decodes_vp9_on_the_processor_as_ffmpeg_does_at_the_files_times() {
    if on_a_gpu() {
        return;
    }
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let want = crcs(&files.join("../../../pieria-gpu/tests/files/vp9-altref-256x144.crc"));
    for kind in ["webm", "mp4"] {
        let name = format!("vp9-altref-256x144.{kind}");
        let mut got = Vec::new();
        let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| {
            got.push((ns, crate::gpu_decode::container::tests::crc32(f.data)));
        };
        let from = (files.join(&name), None);
        let (told, ended) = decoded_through(Api::Auto, (&from.0, from.1), None, &mut out);
        assert_eq!(ended, Ok(got.len() as u64), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, want, "{name}");
        for (n, pair) in times.windows(2).enumerate() {
            let step = pair[1] - pair[0] - 1_000_000_000 / 24;
            assert!(step.abs() <= 1_000_000, "{name}: {n}: {step}");
        }
        assert_eq!((told.len(), told[0].api), (1, "cpu"), "{name}");
    }
}

#[test]
fn encodes_every_picture_once_scaled_and_tone_mapped_too() {
    if on_a_gpu() {
        return;
    }
    let (altref, pq) = ("vp9-altref-256x144.webm", "vp9-pq-256x144.webm");
    for (input, extra, size) in [
        (altref, "", [256, 144]),
        (altref, "--height 72", [128, 72]),
        (pq, "", [256, 144]),
        (pq, "--height 72 --tonemap sdr", [128, 72]),
    ] {
        let (out, done) = run(input, &format!("--format mp4 --qp 30 {extra}"));
        let s = done.unwrap_or_else(|f| panic!("{input} {extra}: {}", f.message));
        assert_eq!((s.decode_api, s.encode_api), ("cpu", "cpu"), "{input}");
        assert_eq!(([s.width, s.height], s.bit_depth), (size, 8), "{input}");
        let times = source_times(input);
        assert_eq!(s.pictures, times.len() as u64, "{input} {extra}");
        let shown = processor::pictures(&out);
        assert_eq!(shown.len(), times.len(), "{input} {extra}");
        for ((ns, _), want) in shown.iter().zip(times) {
            assert!((hls::ticks(*ns, 90_000) - want).abs() <= 90, "{input}");
        }
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn api_cpu_decodes_vp9_whatever_gpus_there_are() {
    for extra in ["", "--height 72"] {
        let flags = format!("--api cpu --format mp4 --qp 30 {extra}");
        let (out, done) = run("vp9-altref-256x144.webm", &flags);
        let s = done.unwrap();
        assert_eq!((s.decode_api, s.encode_api), ("cpu", "cpu"), "{extra}");
        let times = source_times("vp9-altref-256x144.webm");
        assert_eq!(s.pictures, times.len() as u64, "{extra}");
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn a_later_run_makes_the_later_segments_pictures() {
    if on_a_gpu() {
        return;
    }
    let input = "vp9-altref-256x144.webm";
    let starts = "--starts 0,500000000 --qp 30";
    let pictures = |extra: &str| {
        let (dir, done) = run(input, &format!("{starts} {extra}"));
        assert_eq!(done.unwrap().decode_api, "cpu");
        let pictures = processor::pictures(&dir.join("seg1.ts"));
        let _ = std::fs::remove_dir_all(dir);
        pictures
    };
    let (full, later) = (pictures(""), pictures("--from 1"));
    let times = |p: &[(i64, Vec<u8>)]| p.iter().map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(times(&full), times(&later));
    assert_eq!(full.len(), 12);
}

#[test]
fn refuses_with_status_4_what_the_decoder_doesnt_take() {
    if on_a_gpu() {
        return;
    }
    for (input, what) in [
        ("vp9-four-four-four.webm", "4:2:0"),
        ("vp9-twelve-bit.webm", "12 bits a sample"),
    ] {
        let (out, done) = run(input, "--starts 0 --qp 30");
        let refused = done.unwrap_err();
        assert_eq!(refused.code, 4, "{input}: {}", refused.message);
        assert!(refused.message.contains(what), "{}", refused.message);
        let _ = std::fs::remove_dir_all(out);
    }
}
