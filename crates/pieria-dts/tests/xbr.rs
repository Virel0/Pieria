//! Decodes the streams with XBR residuals that `tests/files/make.sh` writes with the crate's frame
//! writer (over a 5.1 core with transients and the 7-bit scale factor table; over a 7.1 stream's
//! core and its XXCH channels, whose `SHUFF` and transient modes aren't the core's; the same with
//! the first set damaged; and with XCH in the core frame beside XXCH in the substream) and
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
        // ext-xbr-damaged's first set ends in a broken DSYNC word in every frame.
        let damaged = name.contains("damaged");
        assert!(frame.complete, "{name}: XBR stepped over");
        assert_eq!(frame.damaged, damaged, "{name}");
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
    // Every channel of each: 5.1, then three 7.1 streams (XXCH and XBR, the same with XBR's
    // first set damaged, and with XCH in the core frame beside them).
    assert_eq!(lines, 6 + 8 + 8 + 8);
}
