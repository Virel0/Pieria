use std::path::{Path, PathBuf};

use pieria_headers::aac::parse_adts;

use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn file(crate_name: &str, name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files");
    dir.join(name).to_string_lossy().into_owned()
}

/// A file in a folder of the test's own, removed with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pieria-aac-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file's first audio stream through Pieria's decoding: channels, rate and samples per
/// channel.
fn decoded(path: &str) -> (u8, u32, u64) {
    let (mut channels, mut rate, mut samples) = (0, 0, 0u64);
    pieria_audio::each_block(
        &open(&path.into()).unwrap(),
        None,
        &Limits::default(),
        |a, _| {
            (channels, rate) = shape(a);
            samples += a.len() as u64;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    (channels, rate, samples)
}

#[test]
fn reads_its_options() {
    let o = options(&args(&[
        "--threads",
        "3",
        "in.flac",
        "out.m4a",
        "--to",
        "aac",
        "--bitrate",
        "192",
        "--channels",
        "2",
        "--format",
        "adts",
        "--tag",
        "title=A=B",
    ]))
    .unwrap();
    assert_eq!(o.threads, Threads::new(3));
    assert_eq!((o.bit_rate, o.channels, o.adts), (Some(192), Some(2), true));
    assert_eq!(o.tags[0], Tag::Text(*b"\xA9nam", "A=B".to_owned()));
    let q = options(&args(&["in", "out", "--to", "aac", "--quality", "3"])).unwrap();
    assert_eq!((q.quality, q.bit_rate, q.adts), (Some(3), None, false));
    for bad in [
        &["in", "--to", "aac"][..],
        &["in", "out", "--to", "aac", "--channels", "6"],
        &["in", "out", "--to", "aac", "--bitrate", "0"],
        &["in", "out", "--to", "aac", "--quality", "10"],
        &[
            "in",
            "out",
            "--to",
            "aac",
            "--quality",
            "1",
            "--bitrate",
            "128",
        ],
        &["in", "out", "--to", "aac", "--format", "mp4"],
        &["in", "out", "--to", "aac", "--tag", "no-value"],
        &["in", "out", "--to", "aac", "--loud"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
    assert!(wanted(&args(&["in", "out", "--to", "aac"])));
    assert!(!wanted(&args(&["in", "out", "--to", "mp3"])));
}

#[test]
fn converts_and_reads_back_whole() {
    let dir = Scratch::new("whole");
    // (source, channels and rate out, samples out): the WAV file is 5.1; 6.1 and 7.1 fold into
    // 5.1.
    for (source, channels, rate, samples) in [
        (file("pieria-audio", "flac.flac"), 2, 8000, 4000),
        (file("pieria-audio", "pcm-float.aifc"), 2, 8000, 4000),
        (file("pieria-audio", "pcm.wav"), 6, 8000, 4000),
        (file("pieria-flac", "channels-1.flac"), 1, 48_000, 960),
        (file("pieria-flac", "channels-3.flac"), 3, 48_000, 960),
        (file("pieria-flac", "channels-5.flac"), 5, 48_000, 960),
        (file("pieria-flac", "channels-6.flac"), 6, 48_000, 960),
        (file("pieria-flac", "channels-7.flac"), 6, 48_000, 960),
        (file("pieria-flac", "channels-8.flac"), 6, 48_000, 960),
    ] {
        let out = dir.path("out.m4a");
        run(&args(&[&source, &out, "--to", "aac", "--bitrate", "256"])).expect(&source);
        assert_eq!(decoded(&out), (channels, rate, samples), "{source}");
    }
    // Resampled: the source's 10 ms at 176.4 kHz come out as 10 ms at 96 kHz.
    let out = dir.path("rate.m4a");
    let source = file("pieria-flac", "rate-176400.flac");
    run(&args(&[&source, &out, "--to", "aac", "--quality", "2"])).unwrap();
    let (channels, rate, samples) = decoded(&out);
    assert_eq!((channels, rate), (1, 96_000));
    assert!(samples.abs_diff(960) <= 1, "{samples}");
}

#[test]
fn writes_adts_frames_one_after_another() {
    let dir = Scratch::new("adts");
    let out = dir.path("out.aac");
    let source = file("pieria-audio", "flac.flac");
    run(&args(&[&source, &out, "--to", "aac", "--format", "adts"])).unwrap();
    let data = std::fs::read(&out).unwrap();
    let mut at = 0;
    let mut frames = 0;
    while at < data.len() {
        let header = parse_adts(&data[at..]).unwrap();
        assert_eq!((header.sample_rate, header.channels), (8000, Some(2)));
        at += header.frame_length;
        frames += 1;
    }
    assert_eq!(at, data.len());
    // 4000 samples and the encoder's delay of 1024, in frames of 1024; nothing trims ADTS.
    assert_eq!(frames, 5);
    assert_eq!(decoded(&out), (2, 8000, 5 * 1024));
}

#[test]
fn folds_to_mono_and_writes_the_tags_the_same_on_any_threads() {
    let dir = Scratch::new("tags");
    let (one, three) = (dir.path("one.m4a"), dir.path("three.m4a"));
    let source = file("pieria-audio", "flac.flac");
    let common = [
        "--to",
        "aac",
        "--channels",
        "1",
        "--tag",
        "title=Tone",
        "--tag",
        "x=y",
    ];
    let mut list = vec!["--threads", "1", source.as_str(), one.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let mut list = vec!["--threads", "3", source.as_str(), three.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let data = std::fs::read(&one).unwrap();
    assert_eq!(data, std::fs::read(&three).unwrap());
    assert_eq!(decoded(&one), (1, 8000, 4000));
    let find = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    assert!(find(b"\xA9nam\0\0\0\x14data\0\0\0\x01\0\0\0\0Tone"));
    assert!(find(b"\xA9too\0\0\0\x16data\0\0\0\x01\0\0\0\0Pieria"));
    assert!(!find(b"x\0\0\0"));
    // The roll group and the edit past the encoder's delay.
    assert!(find(b"sgpd\x01\0\0\0roll\0\0\0\x02\0\0\0\x01\xff\xff"));
    assert!(find(b"elst\0\0\0\0\0\0\0\x01\0\0\x0f\xa0\0\0\x04\0"));
}

#[test]
fn tells_why_it_stopped() {
    let dir = Scratch::new("why");
    let out = dir.path("out.m4a");
    let mono = file("pieria-flac", "channels-1.flac");
    let fail = |list: &[&str]| run(&args(list)).unwrap_err().code;
    assert_eq!(fail(&[&mono, &out, "--to", "aac", "--channels", "2"]), 4);
    // Quad has no configuration here, and folding it into 5.0 would mean more channels.
    let quad = file("pieria-flac", "channels-4.flac");
    assert_eq!(fail(&[&quad, &out, "--to", "aac"]), 4);
    assert!(run(&args(&[&quad, &out, "--to", "aac", "--channels", "2"])).is_ok());
    assert_eq!(fail(&[&mono, &out, "--to", "aac", "--bitrate", "x"]), 2);
    assert_eq!(fail(&["/nonexistent/in.flac", &out, "--to", "aac"]), 3);
    let text = dir.path("text.txt");
    std::fs::write(&text, b"not audio").unwrap();
    assert_eq!(fail(&[&text, &out, "--to", "aac"]), 4);
}
