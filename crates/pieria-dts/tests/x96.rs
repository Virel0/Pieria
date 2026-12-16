//! Lossless (XLL) audio at 96 kHz over 48 kHz cores, and XBR over X96: the xll-x96* streams the
//! crate's frame writer makes carry a lossless frame of zero residual after each core frame, so
//! ffmpeg's decode of them is its fixed-point decode of the core at twice its rate, which
//! `tests/files/xll_ext.py` stored as each channel's CRC-32 in
//! `tests/files/xll-x96-reference.txt`; `FixedDecoder` and `Lossless` must give every channel bit
//! for bit. ext-x96-xbr, the 7.1 one lossy, is compared in floating point with ffmpeg's decode
//! sampled in `tests/files/x96-reference.txt`, as `extensions.rs` compares the others.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_dts::{Core, Decoder, FixedDecoder, Lossless, lossless_data};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Each channel of `data` by speaker bit, its core decoded by `FixedDecoder` and handed to
/// `Lossless`, and the rate.
fn lossless(data: &[u8]) -> (BTreeMap<u32, Vec<i32>>, u32) {
    let (mut fixed, mut lossless) = (FixedDecoder::default(), Lossless::default());
    let (mut out, mut rate): (BTreeMap<u32, Vec<i32>>, u32) = (BTreeMap::new(), 0);
    let mut at = 0;
    while at < data.len() {
        let found = lossless_data(&data[at..]).unwrap().unwrap();
        let core = fixed.decode(&data[at..]).unwrap();
        assert!(core.complete);
        let core = Core {
            mask: core.speakers,
            len: core.len,
            samples: core.samples,
        };
        let decoded = lossless.decode(found.xll, true, Some(core)).unwrap();
        rate = decoded.audio.sample_rate;
        let speakers = (0..32)
            .map(|b| 1u32 << b)
            .filter(|b| decoded.speakers & b != 0);
        for (c, speaker) in speakers.enumerate() {
            out.entry(speaker)
                .or_default()
                .extend_from_slice(decoded.audio.channel(c).unwrap());
        }
        at += found.size;
    }
    (out, rate)
}

#[test]
fn lossless_over_cores_at_twice_their_rate_is_ffmpegs() {
    let text = String::from_utf8(bytes("xll-x96-reference.txt")).unwrap();
    let mut files: BTreeMap<&str, Vec<(u32, usize, u32)>> = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let [name, _, bit, count, crc] = f.as_slice() else {
            panic!("a short line");
        };
        files.entry(name).or_default().push((
            bit.parse().unwrap(),
            count.parse().unwrap(),
            u32::from_str_radix(crc, 16).unwrap(),
        ));
    }
    // 5.1 with X96 and XBR, a loud 3/2 core, and 7.1 as DTS-HD High Resolution carries it.
    assert_eq!(files.len(), 3);
    for (name, channels) in files {
        let (decoded, rate) = lossless(&bytes(name));
        assert_eq!(rate, 96_000, "{name}");
        let speakers: Vec<u32> = decoded.keys().copied().collect();
        let want: Vec<u32> = channels.iter().map(|c| c.0).collect();
        assert_eq!(speakers, want, "{name}");
        for (bit, count, crc) in channels {
            let samples = &decoded[&bit];
            assert_eq!(samples.len(), count, "{name} {bit:#x}");
            let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            assert_eq!(pieria_bits::crc32_ieee(&raw), crc, "{name} {bit:#x}");
        }
    }
}

#[test]
fn x96_without_lossless_audio_is_refused_in_fixed_point() {
    // The lossy 7.1 stream: no lossless audio says what rate its core comes out at.
    let e = FixedDecoder::default()
        .decode(&bytes("ext-x96-xbr.dtshd"))
        .unwrap_err();
    assert!(matches!(e, pieria_core::Error::Unsupported { .. }), "{e:?}");
}

/// Each channel of the lossy stream in file `name`, every frame whole.
fn lossy(name: &str) -> Vec<Vec<f32>> {
    let data = bytes(name);
    let mut decoder = Decoder::default();
    let (mut at, mut channels) = (0, Vec::new());
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(frame.complete && !frame.damaged, "{name}");
        assert_eq!(frame.audio.sample_rate, 96_000);
        channels.resize(usize::from(frame.audio.channels), Vec::new());
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        at += len;
    }
    channels
}

#[test]
fn xbr_over_x96_matches_ffmpeg() {
    let text = String::from_utf8(bytes("x96-reference.txt")).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, channel, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let channels = decoded
            .entry(name.to_string())
            .or_insert_with(|| lossy(name));
        let samples = &channels[channel.parse::<usize>().unwrap()];
        let n = picks.len();
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * (samples.len() - 1) / (n - 1)];
            let want: f32 = want.parse().unwrap();
            assert!((got - want).abs() < 5e-6, "{line}: sample {k} is {got}");
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
            / samples.len() as f64)
            .sqrt();
        let want: f64 = rms.parse().unwrap();
        assert!(
            (ours - want).abs() <= 1e-4 * want + 1e-7,
            "{line}: RMS {ours}"
        );
        lines += 1;
    }
    assert_eq!(lines, 8);
}
