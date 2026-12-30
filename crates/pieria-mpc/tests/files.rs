//! Decodes the test files `tests/files/make.sh` makes and checks them against what the makers'
//! decoder makes of them (`reference.txt` and `reference.f32`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::{Error, Limits};
use pieria_mpc::{Info, each_block, read};

/// The furthest a sample may be from the makers' decoder's: a 60th of a 16-bit step.
const NEAR: f32 = 5e-7;

fn load(name: &str) -> Vec<u8> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    std::fs::read(folder.join(name)).unwrap()
}

/// A file's header and samples from `from` on, interleaved.
fn decode(data: &[u8], from: u64) -> Result<(Info, Vec<f32>), Error> {
    let limits = Limits::default();
    let file = read(data, &limits)?;
    let mut samples = Vec::new();
    each_block(data, &file, &limits, from, |block| {
        assert_eq!(block.sample_rate, file.info.sample_rate);
        assert_eq!(block.channels, file.info.channels);
        block.interleave(&mut samples);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((file.info, samples))
}

/// Each file's name, sample rate, channels and samples per channel, and every 61st sample.
fn reference() -> Vec<(String, u32, u8, usize, Vec<f32>)> {
    let values = load("reference.f32");
    let mut values = values
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| f32::from_le_bytes(*v));
    let text = String::from_utf8(load("reference.txt")).unwrap();
    let files = text.lines().map(|line| {
        let part: Vec<&str> = line.split(' ').collect();
        let channels: u8 = part[2].parse().unwrap();
        let len: usize = part[3].parse().unwrap();
        let kept = (len * usize::from(channels)).div_ceil(61);
        let values = values.by_ref().take(kept).collect();
        (
            part[0].to_owned(),
            part[1].parse().unwrap(),
            channels,
            len,
            values,
        )
    });
    files.collect()
}

#[test]
fn files_decode_as_their_makers_decoder_has_them() {
    let reference = reference();
    assert_eq!(reference.len(), 16);
    for (name, rate, channels, len, values) in reference {
        let (info, samples) = decode(&load(&name), 0).unwrap();
        assert_eq!(
            (info.sample_rate, info.channels),
            (rate, channels),
            "{name}"
        );
        assert_eq!(
            info.version,
            if name.starts_with("sv7") { 7 } else { 8 },
            "{name}"
        );
        let got = samples.len() / usize::from(channels);
        assert_eq!(info.samples, Some(got as u64), "{name}");
        // The makers' decoder leaves the end out of a file with no frame to push it out of the
        // filter bank.
        let missing = if name == "sv7-unflushed.mpc" { 481 } else { 0 };
        assert_eq!(got, len + missing, "{name}");
        for (index, (a, b)) in samples.iter().step_by(61).zip(&values).enumerate() {
            assert!((a - b).abs() <= NEAR, "{name} {index}: {a} for {b}");
        }
    }
}

#[test]
fn a_decode_from_any_sample_gives_the_same_ones() {
    for (name, _, channels, ..) in reference() {
        // Noise takes the place it has in the file only in version 7.
        if name == "noise.mpc" {
            continue;
        }
        let data = load(&name);
        let (_, all) = decode(&data, 0).unwrap();
        for from in [1usize, 480, 1152, 2500, 5000, 1 << 40] {
            let (_, part) = decode(&data, from as u64).unwrap();
            let rest = all.get(from * usize::from(channels)..).unwrap_or_default();
            assert_eq!(part, rest, "{name} from {from}");
        }
    }
}

#[test]
fn gains_are_read() {
    let limits = Limits::default();
    let gain = read(&load("sv7-gain.mpc"), &limits).unwrap().info.gain;
    assert_eq!((gain.track, gain.album), (Some(-7.13), Some(2.5)));
    assert_eq!(gain.track_peak, Some(29_000.0 / 32_768.0));
    let none = read(&load("standard.mpc"), &limits).unwrap().info.gain;
    assert_eq!(none, pieria_mpc::Gain::default());
}

#[test]
fn what_is_whole_of_a_cut_or_damaged_file_decodes() {
    for name in ["packets.mpc", "sv7.mpc"] {
        let data = load(name);
        let (_, all) = decode(&data, 0).unwrap();
        let (_, cut) = decode(&data[..data.len() / 2], 0).unwrap();
        assert!(!cut.is_empty() && cut.len() < all.len(), "{name}");
        assert_eq!(cut, all[..cut.len()], "{name}");
    }
    let whole = load("sv7.mpc");
    let (_, all) = decode(&whole, 0).unwrap();
    // A bit of the first frame of version 7: that frame's 1152 samples of two channels are left out.
    let mut data = whole.clone();
    data[28] ^= 0x10;
    let (_, damaged) = decode(&data, 0).unwrap();
    assert_eq!(damaged.len(), all.len() - 1152 * 2);
    // The first frame's length, a bit too long: every frame after it is looked for a bit too late.
    // The header is 168 bits, and the length the 20 after it, in words of 32 bits stored lowest
    // byte first: its lowest bit is the 28th of the sixth word.
    let mut data = whole;
    data[4 + 5 * 4] ^= 0x10;
    assert!(matches!(decode(&data, 0), Err(Error::Invalid { .. })));
}

#[test]
fn other_files_are_refused() {
    let limits = Limits::default();
    for data in [
        &b""[..],
        b"MP+",
        b"MPCK",
        b"MPCKSE\x03",
        b"MPCKSH\x00",
        b"RIFF    WAVE",
    ] {
        assert!(
            matches!(read(data, &limits), Err(Error::Invalid { .. })),
            "{data:?}"
        );
    }
    let old = read(
        &b"MP+\x06 and more after it, enough for a header"[..],
        &limits,
    );
    assert!(matches!(old, Err(Error::Unsupported { .. })));
    let short = read(&load("sv7.mpc")[..20], &limits);
    assert!(matches!(short, Err(Error::Truncated { at: 20 })));
}
