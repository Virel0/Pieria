//! Runs `pieria convert` on test files from the other crates, as a host would, and reads what
//! it wrote back with Pieria's own MP4 reader and ALAC decoder.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_audio::Audio;
use pieria_core::Limits;
use pieria_probe::speakers::{LS, LSR, LSS, RS, RSR, RSS};

fn file(crate_name: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-convert-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn pieria(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

fn convert(source: &Path, out: &Path, extra: &[&str]) -> Output {
    let mut args: Vec<&std::ffi::OsStr> = vec!["convert".as_ref()];
    let (before, after) = extra.split_at(extra.iter().position(|a| *a == "|").unwrap_or(0));
    args.extend(before.iter().map(std::ffi::OsStr::new));
    args.extend([
        source.as_os_str(),
        out.as_os_str(),
        "--to".as_ref(),
        "alac".as_ref(),
    ]);
    args.extend(after.iter().skip(1).map(std::ffi::OsStr::new));
    pieria(&args)
}

/// Every channel of a file's first audio stream, by speaker where known, as integers moved up
/// to `depth` bits, and the stream's bit depth and rate.
fn decoded(path: &Path) -> (Vec<(u32, Vec<i64>)>, u8, u32) {
    let file = std::fs::File::open(path).unwrap();
    let mut channels: Vec<(u32, Vec<i64>)> = Vec::new();
    let (mut depth, mut rate) = (0, 0);
    pieria_audio::each_block(&file, None, &Limits::default(), |audio, speakers| {
        let Audio::Int(b) = audio else {
            panic!("integer audio")
        };
        (depth, rate) = (b.bits_per_sample, b.sample_rate);
        channels.resize(usize::from(b.channels), (0, Vec::new()));
        for (c, (speaker, to)) in channels.iter_mut().enumerate() {
            // ALAC's one surround pair takes the side or the back pair.
            *speaker = match speakers.get(c).copied().unwrap_or(0) {
                LSS | LSR => LS,
                RSS | RSR => RS,
                s => s,
            };
            to.extend(b.channel(c).unwrap().iter().map(|&s| i64::from(s)));
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    channels.sort_by_key(|c| c.0);
    (channels, depth, rate)
}

#[test]
fn converts_lossless_files_to_alac_that_decodes_to_the_same_samples() {
    let dir = scratch("lossless");
    for (crate_name, name, depth) in [
        ("pieria-flac", "rate-48000.flac", 16),
        ("pieria-flac", "bits-24.flac", 24),
        ("pieria-flac", "bits-12.flac", 16),
        ("pieria-flac", "bits-20.flac", 24),
        ("pieria-flac", "bits-32.flac", 32),
        ("pieria-flac", "channels-1.flac", 16),
        ("pieria-flac", "channels-3.flac", 16),
        ("pieria-flac", "channels-6.flac", 16),
        ("pieria-flac", "channels-7.flac", 16),
        ("pieria-pcm", "s24.mkv", 24),
        ("pieria-audio", "pcm-four.mka", 16),
        ("pieria-audio", "alac.m4a", 24),
    ] {
        let source = file(crate_name, name);
        let out = dir.join(format!("{name}.m4a"));
        let ran = convert(&source, &out, &[]);
        assert!(ran.status.success(), "{name}: {ran:?}");
        let (want, from, rate) = decoded(&source);
        let (got, to, out_rate) = decoded(&out);
        assert_eq!((to, out_rate), (depth, rate), "{name}");
        let up = u32::from(to - from.min(to));
        let want: Vec<(u32, Vec<i64>)> = want
            .into_iter()
            .map(|(s, c)| (s, c.into_iter().map(|x| x << up).collect()))
            .collect();
        // Speakers unknown in the source are known in ALAC: compare the samples alone there.
        if want.iter().any(|c| c.0 == 0) {
            let mut a: Vec<_> = want.into_iter().map(|c| c.1).collect();
            let mut b: Vec<_> = got.into_iter().map(|c| c.1).collect();
            a.sort();
            b.sort();
            assert_eq!(a, b, "{name}");
        } else {
            assert_eq!(want, got, "{name}");
        }
    }
}

#[test]
fn writes_the_movie_first_with_the_tags_given() {
    let dir = scratch("tags");
    let out = dir.join("tagged.m4a");
    let ran = convert(
        &file("pieria-flac", "level-5.flac"),
        &out,
        &[
            "|",
            "--tag",
            "title=Tone",
            "--tag",
            "track=3/12",
            "--tag",
            "unknown=x",
        ],
    );
    assert!(ran.status.success(), "{ran:?}");
    let bytes = std::fs::read(&out).unwrap();
    let at = |kind: &[u8]| bytes.windows(kind.len()).position(|w| w == kind).unwrap();
    assert_eq!(&bytes[4..12], b"ftypM4A ");
    assert!(at(b"moov") < at(b"mdat"));
    assert!(at(b"\xA9nam\x00\x00\x00\x14data\x00\x00\x00\x01\x00\x00\x00\x00Tone") > 0);
    assert!(at(b"\xA9too\x00\x00\x00\x16data\x00\x00\x00\x01\x00\x00\x00\x00Pieria") > 0);
    assert!(
        at(b"trkn\x00\x00\x00\x18data\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x03\x00\x0c") > 0
    );
    assert!(!bytes.windows(7).any(|w| w == b"unknown"));
    let movie = pieria_mp4::read(&bytes[..], &Limits::default()).unwrap();
    assert!(!movie.fragmented);
    assert_eq!(movie.tracks[0].entries[0].format.0, *b"alac");
}

#[test]
fn makes_the_same_file_on_one_thread_as_on_several() {
    let dir = scratch("threads");
    let source = file("pieria-flac", "channels-6.flac");
    let one = dir.join("one.m4a");
    let four = dir.join("four.m4a");
    assert!(
        convert(&source, &one, &["--threads", "1", "|"])
            .status
            .success()
    );
    assert!(
        convert(&source, &four, &["--threads", "4", "|"])
            .status
            .success()
    );
    assert_eq!(std::fs::read(one).unwrap(), std::fs::read(four).unwrap());
}

#[test]
fn converts_alac_from_mp4_the_same_on_one_thread_as_on_several() {
    // Thirty seconds of a stereo tone at 8 kHz, 59 ALAC frames once converted: enough for
    // every worker to take several runs of frames from an MP4 source.
    let dir = scratch("alac-threads");
    let (rate, seconds, channels) = (8000u32, 30u32, 2u16);
    let frames = rate * seconds;
    let mut wav = Vec::new();
    let data = frames * u32::from(channels) * 2;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for i in 0..frames {
        let t = f64::from(i) / f64::from(rate);
        for f in [440.0, 659.0] {
            let swell = 0.5 + 0.4 * (t / 3.0).sin();
            let v = (swell * (2.0 * std::f64::consts::PI * f * t).sin() * 20000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }
    }
    let source = dir.join("tone.wav");
    std::fs::write(&source, wav).unwrap();
    let alac = dir.join("tone.m4a");
    assert!(convert(&source, &alac, &[]).status.success());
    let one = dir.join("one.m4a");
    let four = dir.join("four.m4a");
    assert!(
        convert(&alac, &one, &["--threads", "1", "|"])
            .status
            .success()
    );
    assert!(
        convert(&alac, &four, &["--threads", "4", "|"])
            .status
            .success()
    );
    assert_eq!(std::fs::read(&one).unwrap(), std::fs::read(&four).unwrap());
    assert_eq!(decoded(&one), decoded(&source));
}

#[test]
fn says_by_its_status_what_it_cant_convert() {
    let dir = scratch("refused");
    let out = dir.join("out.m4a");
    let flac = file("pieria-flac", "level-5.flac");
    for (source, extra, code) in [
        // ffmpeg mixes 7.1 and quad into other speakers for ALAC.
        (file("pieria-flac", "channels-8.flac"), &[][..], 4),
        (file("pieria-flac", "channels-4.flac"), &[], 4),
        (file("pieria-audio", "pcm.mp4"), &[], 4),
        (dir.join("missing.flac"), &[], 3),
        (flac.clone(), &["|", "--tag", "no-equals"], 2),
        (flac.clone(), &["|", "--loud"], 2),
    ] {
        let ran = convert(&source, &out, extra);
        assert_eq!(ran.status.code(), Some(code), "{source:?} {extra:?}");
    }
    let ran = pieria(&[
        "convert".as_ref(),
        flac.as_os_str(),
        out.as_os_str(),
        "--to".as_ref(),
        "wma".as_ref(),
    ]);
    assert_eq!(ran.status.code(), Some(4));
}

/// How many channels a file's first audio stream has.
fn decoded_channels(path: &Path) -> u8 {
    let file = std::fs::File::open(path).unwrap();
    let mut channels = 0;
    pieria_audio::each_block(&file, None, &Limits::default(), |audio, _| {
        channels = match audio {
            Audio::Int(b) => b.channels,
            Audio::Float(b) => b.channels,
        };
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    channels
}

#[test]
fn folds_channels_down_where_asked() {
    let dir = scratch("downmix");
    for (name, extra, channels) in [
        ("channels-6.flac", &["|", "--channels", "2"][..], 2),
        ("channels-8.flac", &["|", "--channels", "6"], 6),
        ("channels-7.flac", &["|", "--levels", "1,0.707,0.316"], 2),
        ("channels-6.flac", &["|", "--channels", "1"], 1),
        // Already stereo: nothing to fold.
        ("stereo-indep.flac", &["|", "--channels", "2"], 2),
    ] {
        let out = dir.join(format!("{name}-{channels}.m4a"));
        let ran = convert(&file("pieria-flac", name), &out, extra);
        assert!(ran.status.success(), "{name}: {ran:?}");
        let (got, depth, _) = decoded(&out);
        assert_eq!((got.len(), depth), (channels, 16), "{name}");
    }
    // AC-3 folds down at the levels asked for like any other source.
    let out = dir.join("ac3.m4a");
    let ran = convert(
        &file("pieria-audio", "ac3.ac3"),
        &out,
        &["|", "--levels", "1,0.707,0.316"],
    );
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(decoded_channels(&out), 2);
    let out = dir.join("refused.m4a");
    for (source, extra, code) in [
        (
            file("pieria-flac", "channels-6.flac"),
            &["|", "--channels", "3"][..],
            2,
        ),
        (
            file("pieria-flac", "channels-6.flac"),
            &["|", "--levels", "1,2,0"],
            2,
        ),
        (
            file("pieria-flac", "channels-1.flac"),
            &["|", "--channels", "2"],
            4,
        ),
    ] {
        let ran = convert(&source, &out, extra);
        assert_eq!(ran.status.code(), Some(code), "{source:?} {extra:?}");
    }
}

#[test]
fn compresses_where_asked() {
    let dir = scratch("compress");
    let source = file("pieria-flac", "level-5.flac");
    let plain = dir.join("plain.m4a");
    let compressed = dir.join("compressed.m4a");
    let dialogue = "threshold=0.063:ratio=3:attack=10:release=250:makeup=2";
    assert!(convert(&source, &plain, &[]).status.success());
    let ran = convert(&source, &compressed, &["|", "--compress", dialogue]);
    assert!(ran.status.success(), "{ran:?}");
    // Compressed audio is encoded as floats are, at 24 bits, and differs from the source.
    let (got, depth, _) = decoded(&compressed);
    let (want, _, _) = decoded(&plain);
    assert_eq!(depth, 24);
    assert_eq!(got.len(), want.len());
    assert_ne!(
        got[0].1.iter().map(|x| x >> 8).collect::<Vec<_>>(),
        want[0].1
    );
    let bad = convert(&source, &compressed, &["|", "--compress", "mode=upward"]);
    assert_eq!(bad.status.code(), Some(2));
    let bad = convert(&source, &compressed, &["|", "--compress", "ratio=50"]);
    assert_eq!(bad.status.code(), Some(5));
}
