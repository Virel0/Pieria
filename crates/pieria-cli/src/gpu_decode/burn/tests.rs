use std::path::PathBuf;

use pieria_gpu::decode::Codec;
use pieria_gpu::picture::Matrix;
use pieria_gpu::picture::burn::Coding;
use pieria_subs::styles::YcbcrMatrix;

use super::*;
use crate::gpu_decode::{Api, first_api, options, process};

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

fn crates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[test]
fn reads_the_subtitle_options() {
    let o = options(&args("in.h265 -o out.yuv --subtitles a.ass --fonts fonts")).unwrap();
    assert_eq!(o.subtitles.as_deref(), Some("a.ass".as_ref()));
    assert_eq!(o.fonts.as_deref(), Some("fonts".as_ref()));
    assert!(o.wanted.burn && o.wanted.any());
    assert_eq!(first_api(&o), Api::Vulkan, "burning in processes pictures");
    let o = options(&args("in.h265 -o out.yuv --subtitles a.ass")).unwrap();
    assert_eq!(o.fonts, None);
    for bad in [
        "in.h265 -o out.yuv --fonts fonts",
        "in.h265 -o out.yuv --subtitles a.ass --api vaapi",
        "in.h265 -o out.yuv --subtitles",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

#[test]
fn times_each_picture_by_its_place_and_the_frame_rate() {
    assert_eq!(time(0, (1001, 24_000)), 0);
    assert_eq!(time(1, (1001, 24_000)), 41_708_333);
    assert_eq!(time(24_000, (1001, 24_000)), 1_001_000_000_000);
    assert_eq!(time(3, (1, 25)), 120_000_000);
    assert_eq!(time(u64::MAX, (u64::MAX, 1)), i64::MAX);
}

#[test]
fn reads_the_frame_rate_from_the_streams_timing() {
    let files = crates().join("pieria-gpu/tests/files");
    for (name, codec, frame) in [
        ("high-176x144.h264", Codec::H264, (2, 30)),
        ("hevc-main10-176x144.h265", Codec::H265, (1, 24)),
    ] {
        let data = std::fs::read(files.join(name)).unwrap();
        let mut stream = process::Stream::default();
        for unit in pieria_headers::nal::annex_b(&data) {
            stream.see(codec, unit, &Limits::default());
        }
        assert_eq!(stream.frame, Some(frame), "{name}");
    }
}

fn tv(matrix: Matrix) -> Coding {
    Coding {
        matrix,
        full_range: false,
    }
}

#[test]
fn burns_in_with_the_outputs_coding_unless_the_script_names_one() {
    let mut stream = process::Stream {
        sequence: true,
        height: 1080,
        ..process::Stream::default()
    };
    let mut wanted = process::Wanted {
        burn: true,
        ..process::Wanted::default()
    };
    let keep = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(
        keep.burn_in,
        Some(tv(Matrix::Bt709)),
        "the stream's, by its height"
    );
    stream.height = 480;
    let p = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(p.burn_in, Some(tv(Matrix::Bt601)));
    wanted.take("--matrix", "bt709");
    let p = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(p.burn_in, Some(tv(Matrix::Bt709)));
    let plain = process::Wanted::default();
    assert_eq!(stream.process(&plain).unwrap(), None);
}

#[test]
fn codes_colours_as_the_scripts_ycbcr_matrix_says() {
    let own = Coding {
        matrix: Matrix::Bt709,
        full_range: true,
    };
    let pc = |matrix| Coding {
        matrix,
        full_range: true,
    };
    for (ycbcr, expected) in [
        (YcbcrMatrix::Video, own),
        (YcbcrMatrix::Bt601 { full_range: false }, tv(Matrix::Bt601)),
        (YcbcrMatrix::Bt601 { full_range: true }, pc(Matrix::Bt601)),
        (YcbcrMatrix::Bt709 { full_range: false }, tv(Matrix::Bt709)),
        (YcbcrMatrix::Bt709 { full_range: true }, pc(Matrix::Bt709)),
        (YcbcrMatrix::Fcc { full_range: true }, pc(Matrix::Bt601)),
        (
            YcbcrMatrix::Smpte240m { full_range: false },
            tv(Matrix::Bt709),
        ),
    ] {
        assert_eq!(coding(ycbcr, own), expected, "{ycbcr:?}");
    }
}

#[test]
fn reads_the_scripts_ycbcr_matrix_and_takes_bt601_without_one() {
    let files = crates().join("pieria-gpu/tests/files");
    let script = Script::read(&files.join("burn.ass").into_os_string(), None).unwrap();
    assert_eq!(script.ycbcr, YcbcrMatrix::Video, "`YCbCr Matrix: None`");
    let script = Script::read(&files.join("colours.ass").into_os_string(), None).unwrap();
    assert_eq!(
        script.ycbcr,
        YcbcrMatrix::Bt601 { full_range: false },
        "left out"
    );
}

#[test]
fn draws_the_script_at_each_pictures_time() {
    let script = crates().join("pieria-gpu/tests/files/burn.ass");
    let fonts = crates().join("pieria-ass/tests/files/fonts");
    let script = Script::read(&script.into_os_string(), Some(&fonts.into_os_string())).unwrap();
    assert_eq!(script.fonts.len(), 3, "every file, the licence too");
    let mut burner = Burner::new(script, (1, 2));
    // Pictures half a second apart: the first event shows in the first two.
    let first = burner.bitmaps(1, [640, 360]).unwrap();
    assert!(!first.is_empty());
    assert!(
        first
            .iter()
            .all(|b| b.x >= 0 && b.y >= 0 && b.x as u32 + b.width <= 640)
    );
    let larger = burner.bitmaps(2, [1280, 720]).unwrap();
    assert!(larger.iter().map(|b| b.width).max() > first.iter().map(|b| b.width).max());
    assert!(
        burner.bitmaps(10, [1280, 720]).unwrap().is_empty(),
        "after the last event"
    );
}

#[test]
fn refuses_a_script_it_cannot_read() {
    let missing = crates().join("pieria-gpu/tests/files/none.ass");
    assert_eq!(
        Script::read(&missing.into_os_string(), None)
            .err()
            .map(|f| f.code),
        Some(3)
    );
}
