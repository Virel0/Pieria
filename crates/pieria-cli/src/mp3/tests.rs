use std::path::{Path, PathBuf};

use pieria_mp3::Header;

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
        let dir = std::env::temp_dir().join(format!("pieria-mp3-{name}-{}", std::process::id()));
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
            (channels, rate) = match a {
                Audio::Int(b) => (b.channels, b.sample_rate),
                Audio::Float(b) => (b.channels, b.sample_rate),
            };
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
        "out.mp3",
        "--to",
        "mp3",
        "--bitrate",
        "192",
        "--channels",
        "2",
        "--tag",
        "title=A=B",
        "--tag",
        "artist=",
    ]))
    .unwrap();
    assert_eq!(o.threads, Threads::new(3));
    assert_eq!((o.bit_rate, o.channels), (Some(192), Some(2)));
    assert_eq!(
        o.tags,
        [
            ("title".to_owned(), "A=B".to_owned()),
            ("artist".to_owned(), String::new())
        ]
    );
    for bad in [
        &["in", "--to", "mp3"][..],
        &["in", "out", "--to", "mp3", "--channels", "6"],
        &["in", "out", "--to", "mp3", "--bitrate", "0"],
        &["in", "out", "--to", "mp3", "--tag", "no-value"],
        &["in", "out", "--to", "mp3", "--loud"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
    assert!(wanted(&args(&["in", "out", "--to", "mp3"])));
    assert!(!wanted(&args(&["in", "out", "--to", "alac"])));
}

#[test]
fn rates_and_bit_rates_are_lames() {
    // The nearest rate MP3 has, as ffmpeg chose for LAME.
    for (from, to) in [
        (30_000, 32_000),
        (46_000, 44_100),
        (88_200, 48_000),
        (176_400, 48_000),
        (25_000, 24_000),
        (13_000, 12_000),
        (5000, 8000),
    ] {
        assert_eq!(rate_for(from), to, "{from}");
    }
    // The nearest bit rate the version has, the lower of two as near; 64 kbit/s at most at
    // MPEG-2.5's rates.
    for (rate, kbps, chosen) in [
        (44_100, 8, 32),
        (44_100, 144, 128),
        (44_100, 150, 160),
        (44_100, 400, 320),
        (22_050, 20, 16),
        (22_050, 150, 144),
        (22_050, 300, 160),
        (11_025, 100, 64),
        (8000, 8, 8),
    ] {
        let settings = Settings::new(rate, 2);
        assert_eq!(
            bit_rate_for(&settings, kbps),
            chosen * 1000,
            "{rate} {kbps}"
        );
    }
}

#[test]
fn converts_and_reads_back_whole() {
    let dir = Scratch::new("whole");
    // (source, channels and rate out, samples out)
    for (source, channels, rate, samples) in [
        (file("pieria-audio", "flac.flac"), 2, 8000, 4000),
        (file("pieria-audio", "pcm-float.aifc"), 2, 8000, 4000),
        (file("pieria-audio", "pcm.wav"), 2, 8000, 4000),
        (file("pieria-flac", "channels-6.flac"), 2, 48_000, 960),
        (file("pieria-flac", "channels-1.flac"), 1, 48_000, 960),
    ] {
        let out = dir.path("out.mp3");
        run(&args(&[&source, &out, "--to", "mp3", "--bitrate", "320"])).unwrap();
        assert_eq!(decoded(&out), (channels, rate, samples), "{source}");
        let data = std::fs::read(&out).unwrap();
        let start = 10
            + data[6..10]
                .iter()
                .fold(0usize, |a, &b| a << 7 | usize::from(b));
        let header = Header::parse(&data[start..]).unwrap();
        assert_eq!(header.sample_rate(), rate);
        assert_eq!(header.channels(), usize::from(channels));
    }
    // Resampled: the source's 10 ms at 176.4 kHz come out as 10 ms at 48 kHz.
    let out = dir.path("rate.mp3");
    let source = file("pieria-flac", "rate-176400.flac");
    run(&args(&[&source, &out, "--to", "mp3"])).unwrap();
    let (channels, rate, samples) = decoded(&out);
    assert_eq!((channels, rate), (1, 48_000));
    assert!(samples.abs_diff(480) <= 1, "{samples}");
}

#[test]
fn folds_to_mono_and_writes_the_tags() {
    let dir = Scratch::new("tags");
    let (one, three) = (dir.path("one.mp3"), dir.path("three.mp3"));
    let source = file("pieria-audio", "flac.flac");
    let common = [
        "--to",
        "mp3",
        "--channels",
        "1",
        "--tag",
        "title=Tone",
        "--tag",
        "x=y",
    ];
    let mut list = vec![source.as_str(), one.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let mut list = vec!["--threads", "3", source.as_str(), three.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let data = std::fs::read(&one).unwrap();
    assert_eq!(data, std::fs::read(&three).unwrap());
    assert_eq!(decoded(&one), (1, 8000, 4000));
    let find = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    assert!(find(b"TIT2\0\0\0\x06\0\0\x03Tone\0"));
    assert!(find(b"TXXX\0\0\0\x05\0\0\x03x\0y\0"));
    assert!(find(b"TSSE\0\0\0\x08\0\0\x03Pieria\0"));
    assert!(find(b"iTunSMPB\0 00000000 0000020F "));
}

#[test]
fn tells_why_it_stopped() {
    let dir = Scratch::new("why");
    let out = dir.path("out.mp3");
    let mono = file("pieria-flac", "channels-1.flac");
    let fail = |list: &[&str]| run(&args(list)).unwrap_err().code;
    assert_eq!(fail(&[&mono, &out, "--to", "mp3", "--channels", "2"]), 4);
    assert_eq!(fail(&[&mono, &out, "--to", "mp3", "--bitrate", "x"]), 2);
    assert_eq!(fail(&["/nonexistent/in.flac", &out, "--to", "mp3"]), 3);
    let text = dir.path("text.txt");
    std::fs::write(&text, b"not audio").unwrap();
    assert_eq!(fail(&[&text, &out, "--to", "mp3"]), 4);
}

#[test]
fn leaves_no_output_when_it_fails() {
    // Nothing to encode in an empty file or one that isn't audio: the conversion fails and the
    // output it created is gone; a file that was there before it started stays.
    let dir = Scratch::new("gone");
    let (out, older) = (dir.path("out.mp3"), dir.path("older.mp3"));
    for (name, data) in [("empty.flac", &b""[..]), ("text.txt", &b"not audio"[..])] {
        let source = dir.path(name);
        std::fs::write(&source, data).unwrap();
        assert!(
            run(&args(&[&source, &out, "--to", "mp3"])).is_err(),
            "{name}"
        );
        assert!(!Path::new(&out).exists(), "{name}");
        std::fs::write(&older, b"older").unwrap();
        assert!(
            run(&args(&[&source, &older, "--to", "mp3"])).is_err(),
            "{name}"
        );
        assert!(Path::new(&older).exists(), "{name}");
    }
}
