//! Decodes the streams with the core's extensions that `tests/files/make.sh` writes with the
//! crate's frame writer (XCH, XXCH and X96 in the core frame; XXCH and X96 in a DTS-HD
//! substream at 96 kHz) and compares every channel with ffmpeg's decode of them, sampled in
//! `tests/files/extensions-reference.txt`, as `files.rs` compares the core's.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_dts::Decoder;

/// Each channel of the stream in file `name`, and its sample rate.
fn decode(name: &str) -> (Vec<Vec<f32>>, u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut decoder = Decoder::default();
    let (mut at, mut channels, mut rate) = (0, Vec::new(), 0);
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(frame.complete, "{name}: a frame with audio stepped over");
        channels.resize(usize::from(frame.audio.channels), Vec::new());
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        rate = frame.audio.sample_rate;
        at += len;
    }
    (channels, rate)
}

#[test]
fn extensions_match_ffmpeg() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/extensions-reference.txt");
    let text = std::fs::read_to_string(path).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, channel, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let (channels, _) = decoded
            .entry(name.to_string())
            .or_insert_with(|| decode(name));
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
    // Every channel of every file: 6.1, 7.1, 5.1 at 96 kHz and 7.1 at 96 kHz.
    assert_eq!(lines, 7 + 8 + 6 + 8);
    let rates: Vec<u32> = decoded.values().map(|d| d.1).collect();
    assert_eq!(rates, [96_000, 96_000, 48_000, 48_000]);
}
