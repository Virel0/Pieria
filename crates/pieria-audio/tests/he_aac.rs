//! HE-AAC and HE-AACv2 through the audio jobs, against ffmpeg's decode of the same files: the
//! rate, the samples per channel, the channels and their speakers, and the samples.
//! `tests/files/make.sh` made the files and `aac-he.txt`; `pieria-aac`'s test files and ffmpeg's
//! whole decodes of them give a sample-by-sample check in MP4, Matroska and ADTS.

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
    assert_eq!(checked, 24);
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
fn parametric_stereo_decodes_whole_as_ffmpeg_decodes_it() {
    // AudioToolbox's HE-AACv2 in ADTS, every sample against ffmpeg's decode.
    let name = "at-hev2-stereo-44k-sine";
    let v2 = std::fs::read(aac_files(&format!("{name}.aac"))).unwrap();
    let want: Vec<f32> = std::fs::read(aac_files(&format!("{name}-ffmpeg.f32")))
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let (rate, speakers, channels) = decode(&v2).unwrap();
    assert_eq!((rate, speakers.as_slice()), (44_100, &[L, R][..]));
    assert_eq!(2 * channels[0].len(), want.len());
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
    assert!(largest <= 1e-5 * peak, "{largest}");
    // Entered past its SBR headers, the stream decodes whole: two channels the same until a
    // header shows parametric stereo, two channels apart from there.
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
    let (_, _, channels) = decode(&late).unwrap();
    assert_eq!(channels[0].len(), 2048 * frames.len());
    let same = 2048 * (frames.len() - 3);
    assert!(channels[0][..same] == channels[1][..same]);
    assert!(channels[0][same..] != channels[1][same..]);
}

#[test]
fn sbr_with_more_than_two_channels_is_an_error_never_a_shorter_stream() {
    // AudioToolbox's HE-AAC in 5.1, raw: the first frame's SBR data starts SBR, which isn't
    // decoded for more than two channels, so the decoder refuses the stream and the job ends
    // with that error, from the first frame and entered part way through alike.
    let data = std::fs::read(here("aac-he-5.1.aac")).unwrap();
    let refused = |data: &[u8]| matches!(decode(data), Err(Error::Unsupported { .. }));
    assert!(refused(&data));
    let n = usize::from(data[3] & 3) << 11 | usize::from(data[4]) << 3 | usize::from(data[5] >> 5);
    assert!(refused(&data[n..]));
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

#[test]
fn a_program_of_one_channel_or_pair_decodes_as_ffmpeg_decodes_it() {
    // AudioToolbox's HE-AAC in ADTS with configuration 0, each frame led by a program of its
    // one element: a pair at 24000 Hz, a single at 22050 Hz, tag 0, nothing else. ffmpeg
    // decodes them to the samples it decodes the files to, as stereo.
    let programs = [
        (
            "at-he-stereo-48k-clicks",
            [0xA0, 0xB0, 0x80, 0x00, 0x04, 0x00, 0x00],
        ),
        (
            "at-he-mono-44k-chirp",
            [0xA0, 0xB8, 0x80, 0x00, 0x00, 0x00, 0x00],
        ),
    ];
    for (name, program) in programs {
        let data = std::fs::read(aac_files(&format!("{name}.aac"))).unwrap();
        let mut stream = Vec::new();
        let mut at = 0;
        while at < data.len() {
            let n = usize::from(data[at + 3] & 3) << 11
                | usize::from(data[at + 4]) << 3
                | usize::from(data[at + 5] >> 5);
            let mut header = data[at..at + 7].to_vec();
            let length = n + program.len();
            header[2] &= 0xFE;
            header[3] = (header[3] & 0x3C) | (length >> 11) as u8;
            header[4] = (length >> 3) as u8;
            header[5] = (header[5] & 0x1F) | ((length & 7) << 5) as u8;
            stream.extend(header);
            stream.extend(program);
            stream.extend(&data[at + 7..at + n]);
            at += n;
        }
        let want: Vec<f32> = std::fs::read(aac_files(&format!("{name}-ffmpeg.f32")))
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let peak = want.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        let (_, speakers, channels) = decode(&stream).unwrap();
        // One single's two channels are the front pair, as ffmpeg names them stereo.
        assert_eq!(speakers, [L, R], "{name}");
        assert_eq!(2 * channels[0].len(), want.len(), "{name}");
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
        assert!(largest <= 1e-5 * peak, "{name}: {largest}");
    }
}
