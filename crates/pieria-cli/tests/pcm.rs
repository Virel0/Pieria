//! Runs `pieria pcm` as a host would and checks what it writes against what ffmpeg wrote for
//! the same windows (`pieria-audio`'s `pcm-windows.txt`), on a ramp whose every sample is its
//! place in the stream.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-audio/tests/files")
        .join(name)
}

fn pieria(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

/// `pieria pcm FILE` with `args`, as 16-bit samples; the exit status must be 0.
fn samples(path: &Path, args: &[&str]) -> Vec<i16> {
    let mut all = vec!["pcm", path.to_str().unwrap()];
    all.extend(args);
    let out = pieria(&all);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

/// The ramp's sample at `position`.
fn ramp(position: i64) -> i16 {
    (position.rem_euclid(30_000) - 15_000) as i16
}

/// ffmpeg's windows: from, length, samples, first sample, samples resampled to 3 kHz.
fn windows() -> Vec<(String, String, usize, i16, usize)> {
    std::fs::read_to_string(file("pcm-windows.txt"))
        .unwrap()
        .lines()
        .map(|line| {
            let f: Vec<&str> = line.split(' ').collect();
            let n = |i: usize| f[i].parse::<i64>().unwrap();
            (
                f[0].to_owned(),
                f[1].to_owned(),
                n(2) as usize,
                n(3) as i16,
                n(4) as usize,
            )
        })
        .collect()
}

#[test]
fn windows_hold_what_ffmpeg_wrote() {
    for (from, length, count, first, resampled) in windows() {
        let window = ["--from", from.as_str(), "--duration", length.as_str()];
        let mp4 = samples(
            &file("pcm-ramp.mp4"),
            &[&window[..], &["--format", "s16le"]].concat(),
        );
        assert_eq!((mp4.len(), mp4[0]), (count, first), "from {from}");
        // Sample for sample the ramp: nothing dropped or repeated.
        let start = i64::from(first) + 15_000;
        for (i, &s) in mp4.iter().enumerate() {
            assert_eq!(s, ramp(start + i as i64), "from {from}, sample {i}");
        }
        // Matroska's millisecond times put a window within half a millisecond, two samples at
        // 4,410 Hz; once a second of blocks has been read, exactly where the samples say.
        let mka = samples(
            &file("pcm-ramp.mka"),
            &[&window[..], &["--format", "s16le"]].concat(),
        );
        assert_eq!(mka.len(), count, "from {from}");
        assert!(
            (i32::from(mka[0]) - i32::from(first)).abs() <= 2,
            "from {from}"
        );
        for path in ["pcm-ramp.mp4", "pcm-ramp.mka"] {
            let args = [&window[..], &["--rate", "3000", "--format", "s16le"]].concat();
            assert_eq!(
                samples(&file(path), &args).len(),
                resampled,
                "{path} from {from}"
            );
        }
    }
}

#[test]
fn resampled_windows_start_at_their_first_sample() {
    // A ramp resampled from 4,410 to 3,000 Hz is still a ramp, at 1.47 steps a sample: the
    // output's first sample sits on the window's first input sample, as ffmpeg's does.
    let floats = pieria(&[
        "pcm",
        file("pcm-ramp.mp4").to_str().unwrap(),
        "--from",
        "2.345",
        "--duration",
        "1",
        "--rate",
        "3000",
        "--format",
        "f32le",
    ])
    .stdout;
    let floats: Vec<f32> = floats
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(floats.len(), 3_000);
    let start = 10_341.0 - 15_000.0;
    // Away from the ramp's wrap (at 30,000), each output is the ramp at its time.
    for (j, &x) in floats.iter().enumerate().take(2_000).skip(20) {
        let want = (start + j as f64 * 4_410.0 / 3_000.0) / 32_768.0;
        assert!(
            (f64::from(x) - want).abs() < 2e-4,
            "sample {j}: {x} for {want}"
        );
    }
}

/// A WAV file of 16-bit stereo samples at 8 kHz, written to a scratch folder.
fn stereo_wav(name: &str, frames: &[(i16, i16)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-pcm-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stereo.wav");
    let data: Vec<u8> = frames
        .iter()
        .flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()].concat())
        .collect();
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + data.len() as u32).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data");
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    path
}

#[test]
fn folds_to_mono_as_ffmpeg_does() {
    // ffmpeg's -ac 1 to 16 bits: each side at half, halves up (docs/observations/pcm-windows.md).
    let wav = stereo_wav(
        "mono",
        &[
            (16_384, 0),
            (0, 16_384),
            (16_384, 16_384),
            (32_767, 32_767),
            (-32_768, -32_768),
            (1, 0),
            (3, 0),
        ],
    );
    let mono = samples(&wav, &["--channels", "1", "--format", "s16le"]);
    assert_eq!(mono, [8_192, 8_192, 16_384, 32_767, -32_768, 1, 2]);
    // Kept, the channels come interleaved as they were.
    let both = samples(&wav, &["--format", "s16le"]);
    assert_eq!(&both[..4], [16_384, 0, 0, 16_384]);
}

#[test]
fn measures_what_it_writes_with_loudness() {
    let out = pieria(&[
        "pcm",
        file("pcm-ramp.mp4").to_str().unwrap(),
        "--from",
        "1",
        "--duration",
        "2",
        "--format",
        "f32le",
        "--loudness",
    ]);
    assert!(out.status.success());
    assert_eq!(out.stdout.len(), 2 * 4_410 * 4);
    let line = String::from_utf8(out.stderr).unwrap();
    let measured: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(measured["samples"], 2 * 4_410);
    assert!(measured["integrated_lufs"].as_f64().is_some());
}

#[test]
fn refuses_arguments_it_doesnt_understand() {
    let ramp = file("pcm-ramp.mp4");
    let ramp = ramp.to_str().unwrap();
    for args in [
        vec!["pcm", ramp],
        vec!["pcm", ramp, "--format", "s24le"],
        vec!["pcm", ramp, "--format", "s16le", "--channels", "6"],
        vec!["pcm", ramp, "--format", "s16le", "--from", "-1"],
        vec!["pcm", ramp, "--format", "s16le", "--rate", "0"],
        vec!["pcm", ramp, "--format", "s16le", "--speed", "2"],
    ] {
        assert_eq!(pieria(&args).status.code(), Some(2), "{args:?}");
    }
    let missing = pieria(&["pcm", "/path/to/nothing.mka", "--format", "s16le"]);
    assert_eq!(missing.status.code(), Some(3));
}

#[test]
fn a_window_past_the_end_is_empty() {
    let out = samples(&file("pcm-ramp.mka"), &["--from", "9", "--format", "s16le"]);
    assert!(out.is_empty());
}

#[test]
fn a_late_stream_s_window_counts_from_the_file_s_start() {
    // ffmpeg, on the MP4 ramp half a second late by an empty edit (its start time 0.5 s):
    // `-ss 1 -t 1` gave 4,410 samples from -10,590, `-ss 2.345` from -4,659.
    let late = file("pcm-ramp-late.mp4");
    for (from, first) in [("1", -10_590), ("2.345", -4_659)] {
        let out = samples(
            &late,
            &["--from", from, "--duration", "1", "--format", "s16le"],
        );
        assert_eq!((out.len(), out[0]), (4_410, first), "from {from}");
    }
}

#[test]
fn dts_6_1_comes_in_ffmpeg_s_order() {
    // ffmpeg's 6.1, FL FR FC LFE BC SL SR, from the DTS ES stream with XCH that ffmpeg's decode
    // of is sampled in `pieria-dts`'s `extensions-reference.txt`, one line per decoder channel:
    // L, C, R, Ls, Rs, LFE, Cs, which ffmpeg gives as its channels 0, 2, 1, 5, 6, 3, 4.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-dts/tests/files");
    let out = pieria(&[
        "pcm",
        dir.join("ext-xch.dts").to_str().unwrap(),
        "--format",
        "f32le",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let all: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let reference = std::fs::read_to_string(dir.join("extensions-reference.txt")).unwrap();
    let ffmpeg = [0, 2, 1, 5, 6, 3, 4];
    let mut lines = 0;
    for line in reference.lines().filter(|l| l.starts_with("ext-xch.dts ")) {
        let f: Vec<&str> = line.split(' ').collect();
        let channel = ffmpeg[f[1].parse::<usize>().unwrap()];
        let samples: Vec<f32> = all.iter().skip(channel).step_by(7).copied().collect();
        let picks = &f[3..];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * (samples.len() - 1) / (picks.len() - 1)];
            let want: f32 = want.parse().unwrap();
            assert!((got - want).abs() < 5e-6, "{line}: sample {k} is {got}");
        }
        lines += 1;
    }
    assert_eq!(lines, 7);
}
