//! Decodes the Matroska files `tests/files/make.sh` made (libvorbis's encoder at several
//! qualities, rates and channel counts, and ffmpeg's own) and compares the audio with another
//! decoder's, sampled in `tests/files/reference.txt`: ffmpeg's float decode, which this decoder
//! matches to float rounding, or for ffmpeg's own encoder's file libvorbis's 16-bit decode, as
//! ffmpeg's decoder departs from Vorbis I there (`docs/observations/vorbis-decoding.md`).
//! ffmpeg stops where the Matroska file's timestamps end, a few dozen samples before the last
//! packet's end, so only that much is compared.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::Limits;
use pieria_vorbis::Decoder;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// A file decoded: each channel's samples, the sample rate and the packets.
struct Decoded {
    channels: Vec<Vec<f32>>,
    sample_rate: u32,
    packets: usize,
}

fn decode(name: &str) -> Decoded {
    let data = bytes(name);
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_VORBIS");
    let mut decoder = Decoder::from_codec_private(&track.codec_private, &limits).unwrap();
    let n = usize::from(decoder.identification().channels);
    let mut out = Decoded {
        channels: vec![Vec::new(); n],
        sample_rate: decoder.identification().sample_rate,
        packets: 0,
    };
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |frame| {
        let block = decoder.decode(&frame.data).unwrap();
        assert_eq!(
            (usize::from(block.channels), block.sample_rate),
            (n, out.sample_rate)
        );
        for (c, channel) in out.channels.iter_mut().enumerate() {
            channel.extend_from_slice(block.channel(c).unwrap());
        }
        out.packets += 1;
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn matches_the_reference_decoders() {
    let text = String::from_utf8(bytes("reference.txt")).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, decoder, channel, length, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let d = decoded
            .entry(name.to_string())
            .or_insert_with(|| decode(name));
        let length: usize = length.parse().unwrap();
        let samples = &d.channels[channel.parse::<usize>().unwrap()];
        assert!(samples.len() >= length, "{name}: {} samples", samples.len());
        let samples = &samples[..length];
        // ffmpeg's float output to float rounding; oggdec's rounded to 16 bits.
        let tolerance = if *decoder == "ffmpeg" { 1e-6 } else { 2e-5 };
        let n = picks.len();
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * (length - 1) / (n - 1)];
            let want: f32 = want.parse().unwrap();
            assert!(
                (got - want).abs() < tolerance,
                "{line}: sample {k} is {got}"
            );
        }
        let ours =
            (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / length as f64).sqrt();
        let want: f64 = rms.parse().unwrap();
        assert!(
            (ours - want).abs() <= 1e-5 * want + 1e-7,
            "{line}: RMS {ours}"
        );
        lines += 1;
    }
    // Every file, every channel.
    assert_eq!(lines, 17);
}

#[test]
fn rates_channels_and_lengths() {
    // (file, rate, channels, packets, samples): each packet gives a quarter of its block and
    // the one before, so libvorbis's short (256) and long (2048 at 44.1 and 48 kHz) blocks
    // decide the length; ffmpeg's encoder uses 2048 for both.
    let files = [
        ("stereo-q5.mka", 44_100, 2, 27, 22_144),
        ("stereo-clicks.mka", 44_100, 2, 69, 22_144),
        ("mono-q0.mka", 48_000, 1, 45, 24_000),
        ("stereo-q-1.mka", 22_050, 2, 23, 11_264),
        ("stereo-q10.mka", 48_000, 2, 51, 14_464),
        ("surround-q3.mka", 48_000, 6, 79, 14_464),
        ("ffmpeg-native.mka", 44_100, 2, 23, 22_528),
    ];
    for (name, rate, channels, packets, samples) in files {
        let d = decode(name);
        assert_eq!(
            (
                d.sample_rate,
                d.channels.len(),
                d.packets,
                d.channels[0].len()
            ),
            (rate, channels, packets, samples),
            "{name}"
        );
    }
}

#[test]
fn trimming_keeps_the_part_asked_for() {
    let data = bytes("stereo-q5.mka");
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    let mut whole = Decoder::from_codec_private(&track.codec_private, &limits).unwrap();
    let mut trimmed = Decoder::from_codec_private(&track.codec_private, &limits).unwrap();
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    for frame in &frames[..3] {
        let full: Vec<Vec<f32>> = {
            let b = whole.decode(frame).unwrap();
            (0..2).map(|c| b.channel(c).unwrap().to_vec()).collect()
        };
        trimmed.decode(frame).unwrap();
        let len = full[0].len();
        let b = trimmed.trim(len / 4, len / 2);
        assert_eq!(b.len, len / 2);
        for (c, channel) in full.iter().enumerate() {
            assert_eq!(b.channel(c).unwrap(), &channel[len / 4..len / 4 + len / 2]);
        }
    }
}

#[test]
fn a_header_or_damaged_packet_is_refused_and_decoding_goes_on() {
    let data = bytes("stereo-q5.mka");
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    let [id, _, _] = pieria_vorbis::split_xiph(&track.codec_private).unwrap();
    let mut decoder = Decoder::from_codec_private(&track.codec_private, &limits).unwrap();
    assert!(decoder.decode(id).is_err());
    assert!(decoder.decode(&[]).is_err());
    // Packets cut short anywhere decode to something or are refused, never more samples than
    // two long blocks' worth.
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        frames.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    for frame in &frames[..6] {
        for cut in 0..frame.len() {
            if let Ok(block) = decoder.decode(&frame[..cut]) {
                assert!(block.len <= 2048);
            }
        }
    }
}
