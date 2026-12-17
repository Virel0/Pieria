//! Decodes the DTS-HD LBR stream that `tests/files/make.sh` writes with the crate's LBR writer
//! and compares it with ffmpeg's decode less its floor of noise for the residual part, sampled in
//! `tests/files/lbr-reference.txt`: every 256-sample block's RMS and four of its samples on both
//! channels.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_dts::LbrDecoder;

/// How far a value may be from ffmpeg's, in a block of RMS `rms`: the two transforms round
/// differently, by a few parts in 10^7 of the block's samples, and taking ffmpeg's floor away
/// leaves its output's rounding, up to about 4e-15 where the floor is largest.
fn close(got: f32, want: f32, rms: f32) -> bool {
    (got - want).abs() <= 1e-6 * (want.abs() + rms) + 1e-14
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
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(close(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// How far a value of the noise stream may be from ffmpeg's: as [`close`], plus ffmpeg's floor of
/// noise in the subbands Pieria doesn't decode yet, whose peak is 2.4e-8.
fn near(got: f32, want: f32, rms: f32) -> bool {
    (got - want).abs() <= 1e-6 * (want.abs() + rms) + 3e-8
}

/// Decodes a stream of `tests/files` into its two channels.
fn decode(name: &str) -> [Vec<f32>; 2] {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join(name)).unwrap();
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
    channels
}

/// The noise grid 1 scales in subbands 2 to 9, against ffmpeg's whole output for the stream,
/// sampled in `tests/files/lbr-noise-reference.txt` as `lbr-reference.txt` is.
#[test]
fn grid_1_noise_matches_ffmpeg() {
    let channels = decode("lbr-noise.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-noise-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                near(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(near(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// Level 0's noise, at most about 1e-9, hides under [`near`]'s allowance, so its amplitude is
/// checked on its own: Pieria's frame 9 of the noise stream, where every band is at level 0,
/// projected onto ffmpeg's (`tests/files/lbr-noise-floor.f32`) gives 1. ffmpeg's noise in the
/// subbands Pieria leaves out lies in other lines and barely projects: the projection is 1.008,
/// and level 0 a quarter level louder (2^−2 of level 2's) gives 0.847.
#[test]
fn level_0_noise_matches_ffmpeg() {
    let channels = decode("lbr-noise.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let bytes = std::fs::read(files.join("lbr-noise-floor.f32")).unwrap();
    let want: Vec<f64> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f64::from(f32::from_le_bytes(b)))
        .collect();
    assert_eq!(want.len(), 1024);
    let got = &channels[0][9 * 4096..9 * 4096 + 1024];
    let dot: f64 = got.iter().zip(&want).map(|(&g, w)| f64::from(g) * w).sum();
    let power: f64 = got.iter().map(|&g| f64::from(g).powi(2)).sum();
    assert!(power > 0.0);
    let ratio = dot / power;
    assert!((ratio - 1.0).abs() < 0.03, "projection {ratio}");
}

/// The noise grid 1 scales in subbands 2 to 31, against ffmpeg's whole output for a stream with
/// grid 1 in every frame, so that ffmpeg adds no floor of its own, sampled in
/// `tests/files/lbr-high-reference.txt` as `lbr-reference.txt` is, within [`close`].
#[test]
fn grid_1_noise_in_every_subband_matches_ffmpeg() {
    let channels = decode("lbr-high.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-high-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(close(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// Grid 1 chunks cut short, read as ffmpeg reads them, against ffmpeg's whole output for a
/// stream with grid 1 in every frame, sampled in `tests/files/lbr-cut-reference.txt` as
/// `lbr-reference.txt` is, within [`close`].
#[test]
fn grid_1_chunks_cut_short_match_ffmpeg() {
    let channels = decode("lbr-cut.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-cut-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(close(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// The time samples of subbands 2 to 5, against ffmpeg's whole output for the stream, sampled in
/// `tests/files/lbr-samples-reference.txt` as `lbr-reference.txt` is, within [`near`]: one frame
/// has no grid 1 chunk, where ffmpeg adds its floor.
#[test]
fn time_samples_match_ffmpeg() {
    let channels = decode("lbr-samples.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-samples-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                near(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(near(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// Quantizers that tell every subband apart under each `maxSB`, and chunks cut at the edges of
/// what ffmpeg reads, against ffmpeg's whole output for the stream: its left channel, the same as
/// its right, sampled in `tests/files/lbr-edges-reference.txt` (each 512-sample block's RMS and
/// four of its samples), within [`close`].
#[test]
fn quantizers_and_cuts_match_ffmpeg() {
    let channels = decode("lbr-edges.dtshd");
    assert_eq!(channels[0], channels[1]);
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-edges-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 512;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[0][start..start + 512];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 128];
            assert!(
                close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 512.0).sqrt();
        assert!(close(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, channels[0].len() / 512);
}

/// How far a value of the LPC stream may be from ffmpeg's: as [`close`], with three times its
/// share, as the filter carries the transforms' rounding on (at most 1.9e-6 of the sample plus
/// its block's RMS over every sample of the stream).
fn filtered_close(got: f32, want: f32, rms: f32) -> bool {
    (got - want).abs() <= 3e-6 * (want.abs() + rms) + 1e-14
}

/// Subband 2's LPC synthesis in the left channel, the right left as it is, against ffmpeg's
/// whole output for the stream, sampled in `tests/files/lbr-lpc-reference.txt` as
/// `lbr-reference.txt` is, within [`filtered_close`].
#[test]
fn lpc_matches_ffmpeg() {
    let channels = decode("lbr-lpc.dtshd");
    assert_ne!(channels[0], channels[1]);
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-lpc-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                filtered_close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(filtered_close(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// Subbands 0 and 1 of the high resolution grid chunk, against ffmpeg's whole output for the
/// stream, sampled in `tests/files/lbr-low-reference.txt` as `lbr-reference.txt` is, within
/// [`near`]: one frame has no grid 1 chunk, where ffmpeg adds its floor.
#[test]
fn low_subbands_match_ffmpeg() {
    let channels = decode("lbr-low.dtshd");
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(files.join("lbr-low-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                near(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(near(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}

/// The second time samples chunk at three bit rates, against ffmpeg's whole output for each
/// stream, sampled in its reference as `lbr-reference.txt` is, within [`near`]: one frame of
/// `lbr-second.dtshd` has no grid 1 chunk, where ffmpeg adds its floor.
#[test]
fn second_time_samples_match_ffmpeg() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["lbr-second", "lbr-second-24", "lbr-second-32"] {
        let channels = decode(&format!("{name}.dtshd"));
        let text = std::fs::read_to_string(files.join(format!("{name}-reference.txt"))).unwrap();
        let mut lines = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split(' ').collect();
            let [channel, block, rms, picks @ ..] = fields.as_slice() else {
                panic!("a short line");
            };
            let start = block.parse::<usize>().unwrap() * 256;
            let rms: f32 = rms.parse().unwrap();
            let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
            for (k, want) in picks.iter().enumerate() {
                let got = samples[k * 64];
                assert!(
                    near(got, want.parse().unwrap(), rms),
                    "{name} {line}: sample {k} is {got}"
                );
            }
            let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
            assert!(near(ours as f32, rms, rms), "{name} {line}: RMS {ours}");
            lines += 1;
        }
        assert_eq!(lines, 2 * channels[0].len() / 256);
    }
}

/// Grid 1's stereo part, against ffmpeg's whole output for the stream, sampled in
/// `tests/files/lbr-stereo-reference.txt` as `lbr-reference.txt` is, within [`near`]: one frame
/// has no grid 1 chunk, where ffmpeg adds its floor.
#[test]
fn stereo_part_matches_ffmpeg() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let channels = decode("lbr-stereo.dtshd");
    let text = std::fs::read_to_string(files.join("lbr-stereo-reference.txt")).unwrap();
    let mut lines = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let start = block.parse::<usize>().unwrap() * 256;
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][start..start + 256];
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 64];
            assert!(
                near(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(near(ours as f32, rms, rms), "{line}: RMS {ours}");
        lines += 1;
    }
    assert_eq!(lines, 2 * channels[0].len() / 256);
}
