//! HE-AAC through the audio jobs, against ffmpeg's decode of the same files: the rate, the
//! samples per channel, the channels and their speakers, and the samples. `tests/files/make.sh`
//! made the files and `aac-he.txt`; `pieria-aac`'s test files and ffmpeg's whole decodes of them
//! give a sample-by-sample check in MP4, Matroska and ADTS.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};
use pieria_probe::speakers::{L, R};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn aac_files(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-aac/tests/files")
        .join(name)
}

/// A stream decoded whole: its rate, its channels' speakers, and each channel's samples.
type Decoded = (u32, Vec<u32>, Vec<Vec<f32>>);

fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut rate = 0;
    let mut order = Vec::new();
    let mut channels: Vec<Vec<f32>> = Vec::new();
    each_block(data, None, &Limits::default(), |audio, speakers| {
        let Audio::Float(b) = audio else {
            panic!("AAC decodes to floats")
        };
        assert!(rate == 0 || rate == b.sample_rate, "the rate changed");
        rate = b.sample_rate;
        order = speakers.to_vec();
        channels.resize(usize::from(b.channels), Vec::new());
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(b.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((rate, order, channels))
}

#[test]
fn every_container_matches_ffmpegs_samples() {
    // aac-he.txt: file, channel, rate, length, RMS, then 48 samples evenly from first to last.
    let text = std::fs::read_to_string(here("aac-he.txt")).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let (name, c): (&str, usize) = (f[0], f[1].parse().unwrap());
        let (rate, length): (u32, usize) = (f[2].parse().unwrap(), f[3].parse().unwrap());
        let rms: f64 = f[4].parse().unwrap();
        let (got_rate, speakers, channels) = decode(&std::fs::read(here(name)).unwrap()).unwrap();
        assert_eq!((got_rate, channels.len()), (rate, 2), "{name}");
        // A mono core's two channels are the front pair, as any stereo AAC stream's are.
        assert_eq!(speakers, [L, R], "{name}");
        let ours = &channels[c];
        assert_eq!(ours.len(), length, "{name}");
        // A sample out of place by one would miss by far more than this.
        for (i, want) in f[5..].iter().enumerate() {
            let want: f32 = want.parse().unwrap();
            let got = ours[i * (length - 1) / 47];
            assert!(
                (got - want).abs() <= 1e-5,
                "{name} {c} point {i}: {got} against {want}"
            );
        }
        let our_rms =
            (ours.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / ours.len() as f64).sqrt();
        assert!(
            (our_rms - rms).abs() <= 1e-5,
            "{name} {c}: RMS {our_rms} against {rms}"
        );
        checked += 1;
    }
    assert_eq!(checked, 14);
    // AudioToolbox's ADTS and ffmpeg's copies of it in MP4 and Matroska, which ffmpeg decodes
    // to the same samples, every one of them against ffmpeg's decode.
    for name in ["at-he-stereo-48k-clicks", "at-he-mono-44k-chirp"] {
        let want: Vec<f32> = std::fs::read(aac_files(&format!("{name}-ffmpeg.f32")))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        for container in ["aac", "m4a", "mka"] {
            let data = std::fs::read(aac_files(&format!("{name}.{container}"))).unwrap();
            let (_, _, channels) = decode(&data).unwrap();
            assert_eq!(
                channels.len() * channels[0].len(),
                want.len(),
                "{name}.{container}"
            );
            let largest = want
                .chunks(2)
                .enumerate()
                .flat_map(|(i, pair)| {
                    [
                        (pair[0] - channels[0][i]).abs(),
                        (pair[1] - channels[1][i]).abs(),
                    ]
                })
                .fold(0.0f32, f32::max);
            assert!(largest <= 1e-5 * peak, "{name}.{container}: {largest}");
        }
    }
}

#[test]
fn parametric_stereo_is_an_error_never_a_shorter_stream() {
    let refused = |data: &[u8]| matches!(decode(data), Err(Error::Unsupported { .. }));
    assert!(refused(&std::fs::read(here("aac-hev2.m4a")).unwrap()));
    let v2 = std::fs::read(aac_files("at-hev2-stereo-44k-sine.aac")).unwrap();
    assert!(refused(&v2));
    // Entered past its SBR headers, the stream decodes until a frame shows parametric stereo,
    // then ends in an error.
    let mut frames = Vec::new();
    let mut at = 0;
    while at < v2.len() {
        let n = usize::from(v2[at + 3] & 3) << 11
            | usize::from(v2[at + 4]) << 3
            | usize::from(v2[at + 5] >> 5);
        frames.push(&v2[at..at + n]);
        at += n;
    }
    let late: Vec<u8> = frames[3..]
        .iter()
        .chain(&frames[..3])
        .flat_map(|f| f.iter().copied())
        .collect();
    assert!(refused(&late));
}

#[test]
fn matroskas_codec_delay_counts_at_the_tracks_rate() {
    // `aac-he.mka` gives the core's rate, 22050 Hz, and the output's, 44100 Hz, and a codec
    // delay of 2,112 samples at 44100 Hz. With the output's rate made the core's and the delay
    // made 2,113 samples at 44100 Hz, ffmpeg drops 1,056 decoded samples: the delay at the
    // track's rate, not doubled. 28,672 decoded, so 27,616 left.
    let mut data = std::fs::read(here("aac-he.mka")).unwrap();
    let output = data
        .windows(3)
        .position(|w| w == [0x78, 0xB5, 0x88])
        .unwrap()
        + 3;
    data[output..output + 8].copy_from_slice(&22_050f64.to_be_bytes());
    let delay = data
        .windows(3)
        .position(|w| w == [0x56, 0xAA, 0x84])
        .unwrap()
        + 3;
    let ns = (2113.0 * 1e9 / 44_100.0f64).round() as u32;
    data[delay..delay + 4].copy_from_slice(&ns.to_be_bytes());
    let (rate, _, channels) = decode(&data).unwrap();
    assert_eq!((rate, channels[0].len()), (44_100, 27_616));
}
