//! The crafted streams decode whole, and PCM samples come out as they went in.

use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::*;
use crate::{Decoder, Frame, Stats};

/// Decodes `stream`: its frames' samples and what the decoder counted.
pub(crate) fn decode(stream: &[u8]) -> (Vec<Vec<u8>>, Stats) {
    let mut d = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for nal in annex_b(stream) {
        d.push(nal, &mut sink).expect("a stream the decoder takes");
    }
    d.finish(&mut sink).expect("a stream the decoder takes");
    (frames, d.stats())
}

/// The streams committed for the integration tests, by file name. Each keeps clear of what
/// ffmpeg's decoder was seen to filter otherwise than H.265 says
/// (`docs/observations/hevc-ffmpeg-loop-filters.md`), so ffmpeg's output can be their reference.
pub(crate) fn committed() -> Vec<(&'static str, Config)> {
    let base = Config {
        size: [96, 80],
        pictures: 2,
        segment_every: 7,
        dependent: true,
        ..Config::default()
    };
    vec![
        (
            "crafted-tiles",
            Config {
                seed: 11,
                columns: vec![2, 1, 3],
                rows: vec![1, 4],
                pcm_every: 5,
                qp_delta_depth: Some(1),
                across_tiles: false,
                ..base.clone()
            },
        ),
        (
            "crafted-uniform-tiles",
            Config {
                seed: 12,
                ctb_log2: 5,
                size: [136, 104],
                uniform: Some([3, 2]),
                pcm_every: 9,
                pcm_loop_filter_disabled: true,
                qp_delta_depth: Some(2),
                constrained_intra: true,
                ..base.clone()
            },
        ),
        (
            "crafted-wavefront-10bit",
            Config {
                seed: 13,
                bit_depth: 10,
                wavefront: true,
                segment_every: 3,
                pcm_every: 6,
                sao: true,
                deblocking: false,
                qp_delta_depth: Some(0),
                ..base
            },
        ),
    ]
}

#[test]
fn crafted_streams_decode_whole() {
    for (name, config) in committed() {
        let (frames, stats) = decode(&stream(&config));
        assert_eq!(frames.len(), config.pictures, "{name}");
        let clean = Stats {
            pictures: config.pictures as u64,
            frames: config.pictures as u64,
            ..Stats::default()
        };
        assert_eq!(stats, clean, "{name}");
    }
}

/// Forty streams of random sizes, tiles, segments and tools.
fn layouts() -> Vec<Config> {
    let layout = |seed: u64| {
        let mut r = Random(seed * 77);
        let ctb_log2 = 4 + r.below(3) as u32;
        let size = [
            8 * (2 + r.below(24) as usize),
            8 * (2 + r.below(20) as usize),
        ];
        let ctbs = size.map(|s| s.div_ceil(1 << ctb_log2));
        let tiles = [
            1 + r.below(ctbs[0].min(20) as u64) as usize,
            1 + r.below(ctbs[1].min(22) as u64) as usize,
        ];
        Config {
            seed,
            size,
            pictures: 2,
            ctb_log2,
            bit_depth: if r.one_in(3) { 10 } else { 8 },
            uniform: (seed.is_multiple_of(3) && tiles != [1, 1]).then_some(tiles),
            wavefront: seed % 3 == 1,
            segment_every: r.below(9),
            dependent: r.one_in(2),
            pcm_every: r.below(8),
            pcm_loop_filter_disabled: r.one_in(2),
            sao: r.one_in(2),
            deblocking: !r.one_in(4),
            across_tiles: r.one_in(2),
            qp_delta_depth: r.one_in(2).then(|| r.below(u64::from(ctb_log2) - 2) as u32),
            constrained_intra: r.one_in(3),
            vary_filters: r.one_in(2),
            ..Config::default()
        }
    };
    (1..=40).map(layout).collect()
}

#[test]
fn many_layouts_decode_whole() {
    for config in layouts() {
        let (frames, stats) = decode(&stream(&config));
        assert_eq!(frames.len(), 2, "{config:?}");
        let lost = stats.damaged_slices + stats.skipped_slices + stats.concealed_blocks;
        assert_eq!(lost, 0, "{config:?}");
    }
}

/// Writes the committed crafted streams where `make.sh` wants them: run by that script, with
/// the folder in `HEVC_CRAFTED`.
#[test]
#[ignore = "writes files; tests/files/make.sh runs it"]
fn write_crafted_streams() {
    let folder = std::env::var("HEVC_CRAFTED").expect("HEVC_CRAFTED names the folder");
    for (name, config) in committed() {
        std::fs::write(format!("{folder}/{name}.hevc"), stream(&config)).expect("the file");
    }
    for (name, stream) in random::committed() {
        std::fs::write(format!("{folder}/{name}.hevc"), stream).expect("the file");
    }
    // The random layouts too, where asked, and 200 random streams, to compare them with
    // another decoder.
    if let Ok(folder) = std::env::var("HEVC_CRAFTED_MANY") {
        for seed in 0..200 {
            let (stream, _) = random::stream(seed, 144, |_| {});
            std::fs::write(format!("{folder}/random-{seed}.hevc"), stream).expect("the file");
        }
        for (i, config) in layouts().iter().enumerate() {
            std::fs::write(format!("{folder}/layout-{i}.hevc"), stream(config)).expect("the file");
        }
    }
}
