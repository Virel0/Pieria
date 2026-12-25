use std::path::PathBuf;

use super::*;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_every_option_and_refuses_the_rest() {
    let o = options(&args("in.m2v -o out.y4m --threads 3")).unwrap();
    assert_eq!(
        (o.input.to_str(), o.output.to_str(), o.threads),
        (Some("in.m2v"), Some("out.y4m"), Some(Threads::new(3)))
    );
    assert_eq!(options(&args("in.ts -o out.yuv")).unwrap().threads, None);
    for bad in [
        "in.m2v",
        "in.m2v out.yuv",
        "in.m2v -o",
        "in.m2v -o x --threads 0",
        "in.m2v -o x --threads two",
        "in.m2v -o x --format y4m",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

#[test]
fn shows_each_frame_for_its_field_periods() {
    // Progressive: one, two (repeat_first_field) or three (and top_field_first) frames.
    assert_eq!(shown(true, false, false, 0), (1, 2));
    assert_eq!(shown(true, true, false, 0), (2, 4));
    assert_eq!(shown(true, true, true, 0), (3, 6));
    // Interlaced 3:2 pull-down: 3, 2, 3, 2 fields give frames 2, 1, 1, 1 times.
    let mut before = 0;
    let mut written = Vec::new();
    for repeat in [true, false, true, false, true, false] {
        let (n, fields) = shown(false, repeat, true, before);
        written.push(n);
        before += fields;
    }
    assert_eq!(written, [2, 1, 1, 1, 2, 1]);
}

/// A test file of `pieria-mpeg2`.
fn mpeg2_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-mpeg2/tests/files")
        .join(name)
}

#[test]
fn writes_a_yuv4mpeg2_stream_with_the_streams_description() {
    let out = std::env::temp_dir().join(format!("pieria-decode-{}.y4m", std::process::id()));
    let options = Options {
        input: mpeg2_file("interlaced.m2v").into(),
        output: out.clone().into(),
        threads: Some(Threads::new(2)),
    };
    let summary = decode(&options).unwrap();
    let written = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert_eq!(
        (summary.width, summary.height, summary.chroma),
        (64, 64, "4:2:0")
    );
    assert_eq!(
        (
            summary.frames,
            summary.frames_written,
            summary.concealed_macroblocks
        ),
        (9, 9, 0)
    );
    let header = b"YUV4MPEG2 W64 H64 F25:1 It A1:1 C420mpeg2 XYSCSS=420MPEG2 XCOLORRANGE=LIMITED\n";
    assert!(written.starts_with(header));
    assert_eq!(written.len(), header.len() + 9 * (6 + 64 * 64 * 3 / 2));
}

#[test]
fn says_what_it_cant_decode() {
    let out = std::env::temp_dir().join(format!("pieria-decode-{}.yuv", std::process::id()));
    let options = Options {
        input: mpeg2_file("make.sh").into(),
        output: out.clone().into(),
        threads: Some(Threads::ONE),
    };
    let f = decode(&options).unwrap_err();
    std::fs::remove_file(&out).unwrap();
    assert_eq!(f.code, 5);
}

/// A test file of `pieria-h264` or `pieria-headers`.
fn h264_file(path: &str) -> OsString {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path)
        .into()
}

#[test]
fn decodes_h264_to_raw_planes() {
    let input = h264_file("pieria-h264/tests/files/cabac-weights.h264");
    assert!(h264::is_h264(&input));
    let out = std::env::temp_dir().join(format!("pieria-decode-h264-{}.yuv", std::process::id()));
    let summary = h264::decode(&input, &out.clone().into(), None).unwrap();
    let written = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert_eq!(
        (summary.frames, summary.width, summary.height),
        (10, 128, 96)
    );
    assert_eq!(written.len(), 10 * 128 * 96 * 3 / 2);
    assert_eq!(summary.damaged_slices, 0);
}

#[test]
fn refuses_h264_it_does_not_decode_with_status_4() {
    let out = std::env::temp_dir().join(format!("pieria-decode-422-{}.yuv", std::process::id()));
    let input = h264_file("pieria-headers/tests/files/h264-422.h264");
    let failure = h264::decode(&input, &out.clone().into(), None).unwrap_err();
    let _ = std::fs::remove_file(&out);
    assert_eq!(failure.code, 4);
    assert!(!h264::is_h264(&mpeg2_file("interlaced.m2v").into()));
}

#[test]
fn decodes_h264_alike_on_any_threads_and_lists_each_size() {
    let out = std::env::temp_dir().join(format!("pieria-decode-joined-{}.yuv", std::process::id()));
    let input = h264_file("pieria-h264/tests/files/joined-a-b-a.h264");
    let one = h264::decode(&input, &out.clone().into(), Some(Threads::new(1))).unwrap();
    let written = std::fs::read(&out).unwrap();
    assert_eq!(one.threads, 1);
    let summary = h264::decode(&input, &out.clone().into(), Some(Threads::new(3))).unwrap();
    assert_eq!(summary.threads, 3);
    assert_eq!(std::fs::read(&out).unwrap(), written);
    std::fs::remove_file(&out).unwrap();
    let runs: Vec<(u32, u32, u64)> = summary
        .sizes
        .iter()
        .map(|s| (s.width, s.height, s.frames))
        .collect();
    assert_eq!(runs, [(128, 96, 6), (96, 64, 6), (128, 96, 6)]);
    assert_eq!(
        (summary.width, summary.height, summary.frames),
        (128, 96, 18)
    );
}

#[test]
fn says_the_depth_of_h264_and_lists_each() {
    // 9 and 10 bits are both written in two bytes, which nothing in the pictures tells apart.
    let files = [
        "cabac-temporal.h264",
        "deep/ten-cavlc.264",
        "deep/nine-cavlc.264",
    ];
    let name = |end: &str| {
        std::env::temp_dir().join(format!("pieria-depths-{}.{end}", std::process::id()))
    };
    let (input, out) = (name("264"), name("yuv"));
    let read =
        |f: &&str| std::fs::read(h264_file(&format!("pieria-h264/tests/files/{f}"))).unwrap();
    let decoded = |streams: &[&str]| {
        std::fs::write(&input, streams.iter().flat_map(read).collect::<Vec<u8>>()).unwrap();
        h264::decode(&input.clone().into(), &out.clone().into(), None).unwrap()
    };
    let alone = files.map(|f| decoded(&[f]).bit_depth);
    let together = decoded(&files);
    let bytes = std::fs::read(&out).unwrap().len() as u64;
    std::fs::remove_file(&input).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert_eq!((alone, together.bit_depth), ([8, 10, 9], 8));
    let depths: Vec<u8> = together.sizes.iter().map(|s| s.bit_depth).collect();
    assert_eq!(depths, [8, 10, 9]);
    let size = |s: &h264::Sizes| {
        let samples = u64::from(s.width) * u64::from(s.height) * 3 / 2;
        samples * s.frames * if s.bit_depth > 8 { 2 } else { 1 }
    };
    assert_eq!(together.sizes.iter().map(size).sum::<u64>(), bytes);
}
