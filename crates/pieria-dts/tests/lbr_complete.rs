//! DTS Express through `Decoder`, as a host gets it: every frame it marks complete matches
//! ffmpeg's decode of the crate's crafted LBR streams (`tests/files/make.sh`), and the frames
//! that are complete are those measured (`docs/decisions/dts-lbr.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_dts::Decoder;

/// Each crafted stream, its reference of ffmpeg's decode and how many of its frames are
/// complete: all but those of `lbr-lpc.dtshd` and `lbr-drift.dtshd` whose LPC synthesis isn't
/// taken as matching ffmpeg's decoder.
const STREAMS: [(&str, &str, usize); 13] = [
    ("lbr-tonal.dtshd", "lbr-reference.txt", 11),
    ("lbr-noise.dtshd", "lbr-noise-reference.txt", 10),
    ("lbr-high.dtshd", "lbr-high-reference.txt", 8),
    ("lbr-cut.dtshd", "lbr-cut-reference.txt", 8),
    ("lbr-samples.dtshd", "lbr-samples-reference.txt", 11),
    ("lbr-edges.dtshd", "lbr-edges-reference.txt", 42),
    ("lbr-lpc.dtshd", "lbr-lpc-reference.txt", 21),
    ("lbr-low.dtshd", "lbr-low-reference.txt", 45),
    ("lbr-drift.dtshd", "lbr-drift-reference.txt", 17),
    ("lbr-second.dtshd", "lbr-second-reference.txt", 55),
    ("lbr-second-24.dtshd", "lbr-second-24-reference.txt", 6),
    ("lbr-second-32.dtshd", "lbr-second-32-reference.txt", 6),
    ("lbr-stereo.dtshd", "lbr-stereo-reference.txt", 20),
];

/// The tolerance a complete frame is held to: 1e-6 of each sample plus its block's RMS, plus
/// 3e-8 for blocks so quiet that rounding outweighs that.
fn near(got: f32, want: f32, rms: f32) -> bool {
    (got - want).abs() <= 1e-6 * (want.abs() + rms) + 3e-8
}

/// Decodes a stream of `tests/files` with `Decoder`: its two channels, and whether each frame
/// is complete.
fn decode(name: &str) -> ([Vec<f32>; 2], Vec<bool>) {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join(name)).unwrap();
    let mut decoder = Decoder::default();
    let (mut channels, mut complete) = ([Vec::new(), Vec::new()], Vec::new());
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert_eq!((frame.audio.channels, frame.audio.len), (2, 4096));
        assert_eq!(frame.speakers.len(), 2);
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        complete.push(frame.complete);
        at += len;
    }
    (channels, complete)
}

#[test]
fn frames_marked_complete_match_ffmpeg() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (stream, reference, expected) in STREAMS {
        let (channels, complete) = decode(stream);
        let count = complete.iter().filter(|&&c| c).count();
        assert_eq!(count, expected, "{stream}: complete frames");
        let text = std::fs::read_to_string(files.join(reference)).unwrap();
        let mut checked = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split(' ').collect();
            // `lbr-edges-reference.txt` samples the left channel in blocks of 512, the others
            // each channel in blocks of 256.
            let (channel, block, size, rest) = match fields.as_slice() {
                [block, rest @ ..] if fields.len() == 6 => ("0", block, 512, rest),
                [channel, block, rest @ ..] => (*channel, block, 256, rest),
                _ => panic!("{reference}: a short line"),
            };
            let [rms, picks @ ..] = rest else {
                panic!("{reference}: a short line");
            };
            let start = block.parse::<usize>().unwrap() * size;
            if !complete[start / 4096] {
                continue;
            }
            let rms: f32 = rms.parse().unwrap();
            let samples = &channels[channel.parse::<usize>().unwrap()][start..start + size];
            for (k, want) in picks.iter().enumerate() {
                let got = samples[k * size / picks.len()];
                assert!(
                    near(got, want.parse().unwrap(), rms),
                    "{stream} {line}: sample {k} is {got}"
                );
            }
            let energy = samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
            let ours = (energy / size as f64).sqrt();
            assert!(near(ours as f32, rms, rms), "{stream} {line}: RMS {ours}");
            checked += 1;
        }
        assert!(checked > 0, "{stream}: no frame checked");
    }
}
