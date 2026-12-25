//! The times a transport stream's packets state, told with the blocks they belong to.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::Limits;

/// Each block's length, rate and stated time.
fn blocks(name: &str) -> Vec<(usize, u32, Option<u64>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let source = std::fs::File::open(path.join(name)).unwrap();
    let mut blocks = Vec::new();
    pieria_audio::each_block_stated(&source, None, &Limits::default(), |audio, _, stated| {
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        blocks.push((audio.len(), rate, stated));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    blocks
}

#[test]
fn an_undamaged_streams_times_are_where_its_samples_are() {
    for name in [
        "aac.ts",
        "aac-he-mono.ts",
        "ac3.ts",
        "dts.ts",
        "eac3.ts",
        "latm-lc.ts",
        "latm-dvb-aac.ts",
        "mp2.ts",
        "mp3.ts",
        "opus-5.1.ts",
        "pcm.m2ts",
    ] {
        let blocks = blocks(name);
        let first = blocks[0].2.unwrap();
        let (mut samples, mut stated) = (0, 0);
        for (n, &(len, rate, pts)) in blocks.iter().enumerate() {
            if let Some(pts) = pts {
                let counted = samples * 90_000 / u64::from(rate);
                let off = (pts - first).abs_diff(counted);
                assert!(off <= 90, "{name}: block {n}: {off} ticks off");
                stated += 1;
            }
            samples += len as u64;
        }
        assert!(stated > 1, "{name}: {stated} of {}", blocks.len());
    }
}

#[test]
fn a_file_without_packet_times_states_none() {
    for name in ["aac.mka", "ac3.ac3", "pcm.wav"] {
        assert!(blocks(name).iter().all(|b| b.2.is_none()), "{name}");
    }
}
