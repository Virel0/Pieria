//! Decodes the Matroska and MP4 files `tests/files/make.sh` made with ffmpeg's libopus encoder,
//! a packet per block or sample, and compares the audio with ffmpeg's libopus decode of them,
//! sampled in `tests/files/reference.txt`. That decode is held on a 16-bit grid, so the two
//! differ by up to about 2e-5.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::Limits;
use pieria_headers::opus::{OpusConfig, parse_dops, parse_opus_head};
use pieria_opus::StreamDecoder;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The Opus track's header and packets, from a Matroska or MP4 file.
fn packets(name: &str) -> (OpusConfig, Vec<Vec<u8>>) {
    let data = bytes(name);
    let limits = Limits::default();
    let mut out = Vec::new();
    if !name.ends_with(".mkv") {
        let movie = pieria_mp4::read(&data[..], &limits).unwrap();
        let track = &movie.tracks[0];
        let config = parse_dops(track.entries[0].atom(b"dOps").unwrap()).unwrap();
        pieria_mp4::each_sample(&data[..], &movie, &[track.id], None, &limits, |s| {
            out.push(s.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (config, out)
    } else {
        let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
        let track = &mkv.tracks[0];
        assert_eq!(track.codec_id, "A_OPUS");
        let config = parse_opus_head(&track.codec_private).unwrap();
        pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
            out.push(f.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (config, out)
    }
}

/// Each channel of the file, decoded as `config` says, with the pre-skip dropped.
fn decode_with(name: &str, config: &OpusConfig) -> Vec<Vec<f32>> {
    let (_, packets) = packets(name);
    let mut decoder = StreamDecoder::new(config).unwrap();
    let mut channels = vec![Vec::new(); decoder.channels()];
    for packet in &packets {
        let block = decoder.decode(packet).unwrap();
        assert_eq!(block.sample_rate, 48_000);
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(block.channel(c).unwrap());
        }
    }
    channels
}

/// Each channel of the file, decoded as its header says.
fn decode(name: &str) -> Vec<Vec<f32>> {
    decode_with(name, &packets(name).0)
}

#[test]
fn matches_ffmpeg() {
    let text = String::from_utf8(bytes("reference.txt")).unwrap();
    let mut checked = 0;
    let mut decoded = (String::new(), Vec::new());
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (name, channel) = (fields[0], fields[1].parse::<usize>().unwrap());
        let length: usize = fields[2].parse().unwrap();
        let rms: f32 = fields[3].parse().unwrap();
        let points: Vec<f32> = fields[4..].iter().map(|v| v.parse().unwrap()).collect();
        if decoded.0 != name {
            decoded = (name.to_owned(), decode(name));
        }
        let ours = &decoded.1[channel];
        assert!(
            ours.len() >= length,
            "{name}: {} samples for {length}",
            ours.len()
        );
        let ours = &ours[..length];
        let our_rms = (ours.iter().map(|x| x * x).sum::<f32>() / length as f32).sqrt();
        assert!(
            (our_rms - rms).abs() < 1e-4,
            "{name} {channel}: RMS {our_rms} for {rms}"
        );
        for (i, &want) in points.iter().enumerate() {
            let got = ours[i * (length - 1) / (points.len() - 1)];
            assert!(
                (got - want).abs() < 4e-5,
                "{name} {channel} point {i}: {got} for {want}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 34, "every channel of every file");
}

#[test]
fn containers_carry_the_same_packets() {
    // A Matroska block and an MP4 sample each hold one packet: the same stream decodes alike.
    let (mkv, mkv_packets) = packets("celt-stereo.mkv");
    let (mp4, mp4_packets) = packets("celt-stereo-copy.m4a");
    assert_eq!((mkv.channels, mkv.pre_skip), (mp4.channels, mp4.pre_skip));
    assert_eq!(mkv_packets, mp4_packets);
    assert_eq!(decode("celt-stereo.mkv"), decode("celt-stereo-copy.m4a"));
}

#[test]
fn the_output_gain_scales_the_audio() {
    // 1541 in the header's Q7.8 decibels is 6.02 dB: twice the amplitude, near enough.
    let (mut config, _) = packets("celt-5.1.mkv");
    let plain = decode_with("celt-5.1.mkv", &config);
    config.output_gain = 1541;
    let louder = decode_with("celt-5.1.mkv", &config);
    let factor = 10f32.powf(1541.0 / 5120.0);
    assert!((factor - 2.0).abs() < 1e-3);
    for (a, b) in plain.iter().flatten().zip(louder.iter().flatten()) {
        assert!(
            (factor * a - b).abs() < 1e-6,
            "{a} times {factor} is not {b}"
        );
    }
}

#[test]
fn a_reset_drops_the_pre_skip_again() {
    let (config, packets) = packets("celt-stereo.mkv");
    let mut decoder = StreamDecoder::new(&config).unwrap();
    let first = decoder.decode(&packets[0]).unwrap().len;
    assert_eq!(first, 960 - usize::from(config.pre_skip));
    assert_eq!(decoder.decode(&packets[1]).unwrap().len, 960);
    decoder.reset();
    assert_eq!(decoder.decode(&packets[2]).unwrap().len, first);
}
