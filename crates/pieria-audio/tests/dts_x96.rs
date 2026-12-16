//! DTS-HD Master Audio at 96 kHz over a 48 kHz core, with X96 and XBR, through the audio jobs'
//! entry point: every channel as ffmpeg's decoder gives it (`pieria-dts`'s
//! `tests/files/xll-x96-reference.txt`), the core decoded at twice its rate in fixed point.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::Limits;

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name)
}

#[test]
fn lossless_audio_over_x96_is_ffmpegs() {
    let reference =
        std::fs::read_to_string(here("../pieria-dts/tests/files/xll-x96-reference.txt")).unwrap();
    let want: BTreeMap<u32, u32> = reference
        .lines()
        .filter_map(|l| l.strip_prefix("xll-x96.dtshd "))
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            (
                f[1].parse().unwrap(),
                u32::from_str_radix(f[3], 16).unwrap(),
            )
        })
        .collect();
    assert_eq!(want.len(), 6);
    let data = std::fs::read(here("../pieria-dts/tests/files/xll-x96.dtshd")).unwrap();
    let mut channels: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    each_block(&data, None, &Limits::default(), |audio, speakers| {
        let Audio::Int(block) = audio else {
            panic!("lossless audio as floats");
        };
        assert_eq!(block.sample_rate, 96_000);
        for (c, &speaker) in speakers.iter().enumerate() {
            channels
                .entry(speaker)
                .or_default()
                .extend_from_slice(block.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let got: BTreeMap<u32, u32> = channels
        .iter()
        .map(|(&speaker, samples)| {
            let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            (speaker, pieria_bits::crc32_ieee(&raw))
        })
        .collect();
    assert_eq!(got, want);
}

/// Each block of `data` decoded through the audio jobs' entry point, interleaved.
fn blocks(data: &[u8]) -> Vec<Vec<i32>> {
    let mut out = Vec::new();
    each_block(data, None, &Limits::default(), |audio, _| {
        let Audio::Int(block) = audio else {
            panic!("lossless audio as floats");
        };
        out.push(block.samples.to_vec());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn the_frame_after_damaged_lossless_audio_is_the_undamaged_decode() {
    // The second frame's lossless header broken at 96 kHz, and its substream header at 48 kHz:
    // that frame is lost, and the third comes out as the undamaged stream decodes it, its core
    // carried on from the second's. ffmpeg's decoder decodes the broken frame lossy and gives
    // other samples in the third.
    for (name, sync, offset, bit) in [
        ("xll-x96.dtshd", 0x41A2_9547u32, 6, 0x10u8),
        ("xll-core.dtshd", 0x6458_2025, 5, 0x01),
    ] {
        let whole = std::fs::read(here("../pieria-dts/tests/files").join(name)).unwrap();
        let sync = sync.to_be_bytes();
        let at: Vec<usize> = (0..whole.len() - 4)
            .filter(|&i| whole[i..i + 4] == sync)
            .collect();
        assert_eq!(at.len(), 3, "{name}");
        let mut damaged = whole.clone();
        damaged[at[1] + offset] ^= bit;
        let want = blocks(&whole);
        assert_eq!(want.len(), 3, "{name}");
        assert_eq!(
            blocks(&damaged),
            [want[0].clone(), want[2].clone()],
            "{name}"
        );
    }
}
