//! Decodes the streams with XBR residuals that `tests/files/make.sh` writes with the crate's frame
//! writer (over a 5.1 core with transients; over a 7.1 stream's core and its XXCH channels) and
//! compares every channel with ffmpeg's decode of them, sampled in `tests/files/xbr-reference.txt`
//! as `extensions.rs` compares the other extensions.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_dts::Decoder;

/// Each channel of the stream in file `name`.
fn decode(name: &str) -> Vec<Vec<f32>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let mut decoder = Decoder::default();
    let (mut at, mut channels) = (0, Vec::new());
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(frame.complete && !frame.damaged, "{name}: XBR not decoded");
        channels.resize(usize::from(frame.audio.channels), Vec::new());
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        at += len;
    }
    channels
}

#[test]
fn xbr_matches_ffmpeg() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/xbr-reference.txt");
    let text = std::fs::read_to_string(path).unwrap();
    let mut decoded = BTreeMap::new();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, channel, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let channels = decoded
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
    // Every channel of both: 5.1 and 7.1.
    assert_eq!(lines, 6 + 8);
}
