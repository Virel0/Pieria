use std::path::{Path, PathBuf};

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
        let dir = std::env::temp_dir().join(format!("pieria-opus-{name}-{}", std::process::id()));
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
/// channel, and the samples themselves, planar.
fn decoded(path: &str) -> (u8, u32, u64, Vec<Vec<f32>>) {
    let (mut channels, mut rate, mut samples) = (0, 0, 0u64);
    let mut planar: Vec<Vec<f32>> = Vec::new();
    pieria_audio::each_block(
        &open(&path.into()).unwrap(),
        None,
        &Limits::default(),
        |a, _| {
            let Audio::Float(b) = a else {
                panic!("Opus decodes to floats");
            };
            (channels, rate) = (b.channels, b.sample_rate);
            planar.resize(usize::from(channels), Vec::new());
            for (c, p) in planar.iter_mut().enumerate() {
                p.extend_from_slice(&b.samples[c * b.len..(c + 1) * b.len]);
            }
            samples += b.len as u64;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    (channels, rate, samples, planar)
}

#[test]
fn reads_its_options() {
    let o = options(&args(&[
        "--threads",
        "3",
        "in.flac",
        "out.opus",
        "--to",
        "opus",
        "--bitrate",
        "160",
        "--channels",
        "2",
        "--tag",
        "title=A=B",
    ]))
    .unwrap();
    assert_eq!(o.threads, Threads::new(3));
    assert_eq!((o.bit_rate, o.channels), (Some(160), Some(2)));
    assert_eq!(o.tags, [("title".to_owned(), "A=B".to_owned())]);
    for bad in [
        &["in", "out", "--to", "opus", "--bitrate", "5"][..],
        &["in", "out", "--to", "opus", "--bitrate", "511"],
        &["in", "out", "--to", "opus", "--channels", "3"],
        &["in", "out", "--to", "opus", "--tag", "novalue"],
        &["in", "out", "--to", "opus", "--quality", "3"],
        &["in", "--to", "opus"],
    ] {
        assert_eq!(options(&args(bad)), None, "{bad:?}");
    }
}

#[test]
fn converts_and_reads_back_sample_for_sample() {
    let dir = Scratch::new("whole");
    // (source, channels, samples at 48 kHz): every sample given comes back, no more.
    for (source, channels, samples) in [
        (file("pieria-flac", "channels-6.flac"), 2, 960),
        (file("pieria-flac", "channels-1.flac"), 1, 960),
        (file("pieria-audio", "flac.flac"), 2, 24_000),
    ] {
        let out = dir.path("out.opus");
        run(&args(&[&source, &out, "--to", "opus", "--bitrate", "160"])).unwrap();
        let (c, rate, n, _) = decoded(&out);
        assert_eq!((c, rate, n), (channels, 48_000, samples), "{source}");
        let data = std::fs::read(&out).unwrap();
        // The OpusHead's pre-skip is the encoder's delay.
        let head = data.windows(8).position(|w| w == b"OpusHead").unwrap();
        assert_eq!(u16::from_le_bytes([data[head + 10], data[head + 11]]), 120);
    }
}

#[test]
fn keeps_the_signal() {
    // A 1 kHz tone of 0.5 s comes back at its level, in phase: the pre-skip is exact.
    let dir = Scratch::new("tone");
    let wav = dir.path("tone.wav");
    let len = 24_000usize;
    let mut data = Vec::new();
    for (tag, size) in [(b"RIFF", 36 + 4 * len as u32), (b"WAVE", 0)] {
        data.extend_from_slice(tag);
        if size > 0 {
            data.extend_from_slice(&size.to_le_bytes());
        }
    }
    data.extend_from_slice(b"fmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data");
    data.extend_from_slice(&(4 * len as u32).to_le_bytes());
    let tone: Vec<f32> = (0..len)
        .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
        .collect();
    for &v in &tone {
        let s = (v * 32767.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(&wav, &data).unwrap();
    let out = dir.path("tone.opus");
    run(&args(&[&wav, &out, "--to", "opus"])).unwrap();
    let (_, _, n, planar) = decoded(&out);
    assert_eq!(n, len as u64);
    let (mut signal, mut noise) = (0f64, 0f64);
    for (&a, &b) in tone.iter().zip(&planar[0]).skip(960) {
        signal += f64::from(a).powi(2);
        noise += (f64::from(a) - f64::from(b)).powi(2);
    }
    let snr = 10.0 * (signal / noise).log10();
    assert!(snr > 20.0, "{snr}");
}

#[test]
fn folds_to_mono_and_writes_the_tags() {
    let dir = Scratch::new("tags");
    let (one, three) = (dir.path("one.opus"), dir.path("three.opus"));
    let source = file("pieria-audio", "flac.flac");
    let common = [
        "--to",
        "opus",
        "--channels",
        "1",
        "--tag",
        "title=Tone",
        "--tag",
        "track=3/12",
    ];
    let mut list = vec![source.as_str(), one.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let mut list = vec!["--threads", "3", source.as_str(), three.as_str()];
    list.extend(common);
    run(&args(&list)).unwrap();
    let data = std::fs::read(&one).unwrap();
    assert_eq!(data, std::fs::read(&three).unwrap());
    let (channels, _, samples, _) = decoded(&one);
    assert_eq!((channels, samples), (1, 24_000));
    let find = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    assert!(find(
        b"OpusTags\x06\0\0\0Pieria\x03\0\0\0\x0e\0\0\0encoder=Pieria\x0a\0\0\0title=Tone"
    ));
    assert!(find(b"\x10\0\0\0TRACKNUMBER=3/12"));
}

#[test]
fn tells_why_it_stopped() {
    let dir = Scratch::new("why");
    let out = dir.path("out.opus");
    let mono = file("pieria-flac", "channels-1.flac");
    let fail = |list: &[&str]| run(&args(list)).unwrap_err().code;
    assert_eq!(fail(&[&mono, &out, "--to", "opus", "--channels", "2"]), 4);
    assert_eq!(fail(&[&mono, &out, "--to", "opus", "--bitrate", "x"]), 2);
    assert_eq!(fail(&["/nonexistent/in.flac", &out, "--to", "opus"]), 3);
    let text = dir.path("text.txt");
    std::fs::write(&text, b"not audio").unwrap();
    assert_eq!(fail(&[&text, &out, "--to", "opus"]), 4);
}

#[test]
fn leaves_no_output_when_it_fails() {
    // Nothing to encode in an empty file or one that isn't audio: the conversion fails and the
    // output it created is gone; a file that was there before it started stays.
    let dir = Scratch::new("gone");
    let (out, older) = (dir.path("out.opus"), dir.path("older.opus"));
    for (name, data) in [("empty.flac", &b""[..]), ("text.txt", &b"not audio"[..])] {
        let source = dir.path(name);
        std::fs::write(&source, data).unwrap();
        assert!(
            run(&args(&[&source, &out, "--to", "opus"])).is_err(),
            "{name}"
        );
        assert!(!Path::new(&out).exists(), "{name}");
        std::fs::write(&older, b"older").unwrap();
        assert!(
            run(&args(&[&source, &older, "--to", "opus"])).is_err(),
            "{name}"
        );
        assert!(Path::new(&older).exists(), "{name}");
    }
}
