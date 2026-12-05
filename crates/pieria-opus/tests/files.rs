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
use pieria_opus::Decoder;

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

/// Each channel of the file, decoded, with the pre-skip dropped.
fn decode(name: &str) -> Vec<Vec<f32>> {
    let (config, packets) = packets(name);
    let mut decoder = Decoder::new(config.channels).unwrap();
    let mut channels = vec![Vec::new(); usize::from(config.channels)];
    for packet in &packets {
        let block = decoder.decode(packet).unwrap();
        assert_eq!(block.sample_rate, 48_000);
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(block.channel(c).unwrap());
        }
    }
    let skip = usize::from(config.pre_skip);
    channels.iter_mut().for_each(|c| drop(c.drain(..skip)));
    channels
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
    assert_eq!(checked, 10, "every channel of every file");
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
