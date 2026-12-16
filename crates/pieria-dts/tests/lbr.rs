//! Decodes the DTS-HD LBR stream that `tests/files/make.sh` writes with the crate's LBR writer
//! and compares it with ffmpeg's decode, sampled in `tests/files/lbr-reference.txt`: every
//! 256-sample block's RMS and four of its samples on both channels.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_dts::LbrDecoder;

/// How far a value may be from ffmpeg's: its output carries a floor of about 2e-8 from the
/// residual part, which isn't decoded yet, and the two transforms round differently, by a few
/// parts in 10^7 of the largest sample.
fn close(got: f32, want: f32) -> bool {
    (got - want).abs() <= 1e-6 + 1e-6 * want.abs()
}

#[test]
fn tonal_part_matches_ffmpeg() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join("lbr-tonal.dtshd")).unwrap();
    let mut decoder = LbrDecoder::new();
    let mut channels = [Vec::new(), Vec::new()];
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(!frame.complete);
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        at += len;
    }
    let text = std::fs::read_to_string(files.join("lbr-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                close(got, want.parse().unwrap()),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(
            close(ours as f32, rms.parse().unwrap()),
            "{line}: RMS {ours}"
        );
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}
