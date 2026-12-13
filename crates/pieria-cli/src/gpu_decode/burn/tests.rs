use std::path::PathBuf;
use std::sync::Arc;

use pieria_gpu::decode::Codec;
use pieria_gpu::picture::burn::Coding;
use pieria_gpu::picture::{Matrix, Transfer};
use pieria_subs::styles::YcbcrMatrix;

use std::cell::RefCell;
use std::rc::Rc;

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
    assert_eq!(script.fonts.len(), 2, "the fonts, not the licence");
    let lato = script.fonts[0].clone();
    let mut burner = Burner::new(script, Timing::Rate((1, 2)));
    // Pictures half a second apart: the first event shows in the first two.
    let first = burner.bitmaps(1, [640, 360]).unwrap();
    assert!(!first.is_empty());
    assert!(
        first
            .iter()
            .all(|b| b.x >= 0 && b.y >= 0 && b.x as u32 + b.width <= 640)
    );
    // The renderer shares the font bytes rather than copying them.
    assert!(Arc::strong_count(&lato) > 2);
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

#[test]
fn draws_on_pictures_larger_than_the_default_limits_allow() {
    // 8K: one picture of the frame and its masks take 199 MB, past the 64 MiB default.
    let script = crates().join("pieria-gpu/tests/files/burn.ass");
    let fonts = crates().join("pieria-ass/tests/files/fonts");
    let script = Script::read(&script.into_os_string(), Some(&fonts.into_os_string())).unwrap();
    let mut burner = Burner::new(script, Timing::Rate((1, 2)));
    assert!(!burner.bitmaps(1, [7680, 4320]).unwrap().is_empty());
    let limits = renderer_limits([16_384, 16_384]);
    assert_eq!(limits.max_allocation, 16_384 * 16_384 * 8);
    assert_eq!(renderer_limits([64, 64]), Limits::default());
}

#[test]
fn takes_only_font_files_within_a_total() {
    let lato = crates().join("pieria-ass/tests/files/fonts/Lato-Regular.ttf");
    let dir = std::env::temp_dir().join(format!("pieria-fonts-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..5 {
        std::fs::copy(&lato, dir.join(format!("font{n}"))).unwrap();
    }
    std::fs::write(dir.join("notes.txt"), b"not a font").unwrap();
    let script = crates()
        .join("pieria-gpu/tests/files/burn.ass")
        .into_os_string();
    let read = |max_allocation| {
        let limits = Limits {
            max_allocation,
            ..Limits::default()
        };
        Script::read_within(&script, Some(&dir.clone().into_os_string()), &limits)
    };
    // Five fonts of 96 KB: within four allocations of 200,000 bytes, past four of 100,000.
    let read_all = read(200_000);
    let refused = read(100_000).err().map(|f| f.code);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(read_all.unwrap().fonts.len(), 5, "the text file left out");
    assert_eq!(refused, Some(4));
}

#[test]
fn times_pictures_by_ivfs_timestamps() {
    let stamps = Rc::new(RefCell::new(Stamps {
        tick: (1, 1000),
        pts: vec![0, 40, 1500],
    }));
    let timing = Timing::Stamps(stamps);
    assert_eq!(timing.of(2).unwrap(), 1_500_000_000);
    assert!(timing.of(3).is_err());
}

#[test]
fn burns_subtitles_into_hdr_pictures_at_reference_white() {
    let mut stream = process::Stream {
        sequence: true,
        height: 2160,
        colour: Some(pieria_headers::Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: false,
        }),
        ..process::Stream::default()
    };
    let burn = process::Wanted {
        burn: true,
        ..process::Wanted::default()
    };
    let hdr = |stream: &process::Stream, wanted: &process::Wanted| {
        let p = stream.process(wanted).unwrap().unwrap();
        (p.burn_in, p.burn_in_hdr)
    };
    // A script's coding is read against BT.709 in the output's range, the pictures' white
    // placed at 203 cd/m2 in their transfer.
    let pq = (Some(tv(Matrix::Bt709)), Some(Transfer::Pq));
    assert_eq!(hdr(&stream, &burn), pq, "PQ");
    let mut scaled = burn;
    scaled.take("--scale", "1920x1080");
    assert_eq!(hdr(&stream, &scaled), pq, "PQ, scaled");
    let mut tone_mapped = burn;
    tone_mapped.take("--tonemap", "sdr");
    assert_eq!(
        hdr(&stream, &tone_mapped),
        (Some(tv(Matrix::Bt709)), None),
        "tone-mapped to SDR"
    );
    // Pictures that wouldn't be BT.2100's Y'CbCr are refused.
    let mut matrix = burn;
    matrix.take("--matrix", "bt709");
    assert_eq!(stream.process(&matrix).unwrap_err().code, 4, "--matrix");
    let colour = stream.colour;
    stream.colour = colour.map(|c| pieria_headers::Colour { matrix: 1, ..c });
    assert_eq!(
        stream.process(&burn).unwrap_err().code,
        4,
        "BT.709's matrix"
    );
    stream.colour = colour.map(|c| pieria_headers::Colour {
        transfer: 18,
        full_range: true,
        ..c
    });
    let full = Coding {
        matrix: Matrix::Bt709,
        full_range: true,
    };
    assert_eq!(
        hdr(&stream, &burn),
        (Some(full), Some(Transfer::Hlg)),
        "HLG"
    );
}

#[test]
fn refuses_hdr_burn_in_on_primaries_other_than_bt2020s() {
    let colour = pieria_headers::Colour {
        primaries: 1,
        transfer: 16,
        matrix: 9,
        full_range: false,
    };
    let mut stream = process::Stream {
        sequence: true,
        height: 1080,
        colour: Some(colour),
        ..process::Stream::default()
    };
    let burn = process::Wanted {
        burn: true,
        ..process::Wanted::default()
    };
    assert_eq!(
        stream.process(&burn).unwrap_err().code,
        4,
        "BT.709's primaries"
    );
    for primaries in [2, 9] {
        stream.colour = Some(pieria_headers::Colour {
            primaries,
            ..colour
        });
        let p = stream.process(&burn).unwrap().unwrap();
        assert_eq!(p.burn_in_hdr, Some(Transfer::Pq), "primaries {primaries}");
    }
}

/// Bits written most significant first, as a NAL unit's payload: `(value, bits)` pairs, then
/// the stop bit, with emulation prevention bytes.
fn nal(header: [u8; 2], fields: &[(u64, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, n) in fields {
        bits.extend((0..n).rev().map(|i| (value >> i) & 1 == 1));
    }
    bits.push(true);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut out = header.to_vec();
    let mut zeros = 0;
    for byte in bits
        .chunks(8)
        .map(|b| b.iter().fold(0u8, |a, &bit| a << 1 | u8::from(bit)))
    {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// `value` as an unsigned Exp-Golomb code.
fn ue(value: u64) -> (u64, u32) {
    let length = 64 - (value + 1).leading_zeros();
    (value + 1, 2 * length - 1)
}

#[test]
fn reads_h265_timing_from_the_video_parameter_set() {
    // One layer, one sub-layer, Main profile at level 3, and timing info of 1001/24000 s.
    let mut fields = vec![(0, 4), (1, 1), (1, 1), (0, 6), (0, 3), (1, 1), (0xFFFF, 16)];
    fields.extend([
        (0, 2),
        (0, 1),
        (1, 5),
        (1 << 30, 32),
        (0b1001, 4),
        (0, 43),
        (0, 1),
    ]);
    fields.extend([(90, 8), (1, 1), ue(4), ue(2), ue(0), (0, 6), ue(0)]);
    fields.extend([(1, 1), (1001, 32), (24_000, 32), (0, 1), ue(0), (0, 1)]);
    let vps = nal([0x40, 0x01], &fields);
    let mut stream = process::Stream::default();
    stream.see(Codec::H265, &vps, &Limits::default());
    assert_eq!(stream.vps_frame, Some((1001, 24_000)));
    assert_eq!(
        stream.frame,
        Some((1001, 24_000)),
        "until a sequence says otherwise"
    );
}
mod offset;

#[test]
fn draws_text_whose_font_is_given_nowhere() {
    // Lato is named but no fonts are given: the system's fonts or the built-in one draw it.
    let script = crates().join("pieria-gpu/tests/files/burn.ass");
    let script = Script::read(&script.into_os_string(), None).unwrap();
    assert!(script.fonts.is_empty());
    let sources = script.sources();
    assert!(sources.bundled && sources.folders == pieria_ass::system_folders());
    let mut burner = Burner::new(script, Timing::Rate((1, 2)));
    assert!(!burner.bitmaps(1, [640, 360]).unwrap().is_empty());
}
