//! Crafted streams decode to the frames the crafting made, whatever their settings.

use pieria_core::Limits;

use super::*;
use crate::{Decoder, Frame, Stats};

/// A frame shown: its size and its samples.
pub(crate) type Shown = ([u32; 2], Vec<u8>);

/// Decodes a stream's temporal units: each frame's size and samples, and what the decoder
/// counted.
pub(crate) fn decode(units: &[Vec<u8>]) -> (Vec<Shown>, Stats) {
    decode_point(units, 0)
}

/// As [`decode`], at the operating point `point`.
fn decode_point(units: &[Vec<u8>], point: usize) -> (Vec<Shown>, Stats) {
    let mut d = Decoder::new(&Limits::default());
    d.set_operating_point(point);
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        frames.push((f.size, f.data.to_vec()));
        Ok(())
    };
    for unit in units {
        d.push(unit, &mut sink).expect("a stream the decoder takes");
    }
    d.finish(&mut sink).expect("a stream the decoder takes");
    (frames, d.stats())
}

/// The sizes crafted streams take in turn.
pub(crate) const SIZES: [[usize; 2]; 8] = [
    [64, 64],
    [72, 40],
    [130, 70],
    [16, 16],
    [200, 136],
    [33, 17],
    [8, 8],
    [256, 128],
];

#[test]
fn crafted_streams_decode_to_what_was_crafted() {
    for seed in 0..40 {
        let config = Config::random(seed, SIZES[seed as usize % SIZES.len()]);
        let crafted = craft(&config);
        let (frames, stats) = decode(&crafted.units);
        assert_eq!(
            (stats.damaged_tiles, stats.untidy_tiles),
            (0, 0),
            "seed {seed}: {config:?}"
        );
        assert_eq!(stats.dropped_units, 0, "seed {seed}");
        assert_eq!(frames.len(), crafted.frames.len(), "seed {seed}");
        for (i, (got, want)) in frames.iter().zip(&crafted.frames).enumerate() {
            assert_eq!(got.0, want.0, "seed {seed} frame {i}");
            assert!(got.1 == want.1, "seed {seed} frame {i} differs: {config:?}");
        }
    }
}

#[test]
fn the_second_operating_point_leaves_the_upper_layer_out() {
    let (mut layered, mut ids) = (0, 0);
    for seed in 0..120 {
        let config = Config::random(seed, SIZES[seed as usize % SIZES.len()]);
        ids += usize::from(config.seq.frame_ids.is_some());
        if !config.seq.layers {
            continue;
        }
        let crafted = craft(&config);
        // Every unit shows one frame; the first operating point holds both layers.
        assert_eq!(crafted.frames.len(), crafted.layers.len(), "seed {seed}");
        assert!(crafted.layers.contains(&1), "seed {seed}");
        let (lower, stats) = decode_point(&crafted.units, 1);
        let want: Vec<&Shown> = crafted
            .frames
            .iter()
            .zip(&crafted.layers)
            .filter_map(|(frame, &layer)| (layer == 0).then_some(frame))
            .collect();
        // Nothing predicts from the upper layer, so the lower layer's frames are the same
        // without it, and nothing is missed.
        assert_eq!(lower.iter().collect::<Vec<_>>(), want, "seed {seed}");
        assert_eq!((stats.dropped_units, stats.missing_references), (0, 0));
        assert_eq!(stats.frames as usize, want.len());
        layered += 1;
    }
    // The seeds above hold streams with layers, and streams with frame IDs.
    assert!(
        layered >= 10 && ids >= 20,
        "{layered} with layers, {ids} with frame IDs"
    );
}

#[test]
fn an_operating_point_the_stream_lacks_is_refused() {
    let config = Config::random(3, [64, 64]);
    let crafted = craft(&config);
    let mut d = Decoder::new(&Limits::default());
    d.set_operating_point(if config.seq.layers { 2 } else { 1 });
    let refused = d.push(&crafted.units[0], &mut |_| Ok(())).unwrap_err();
    assert!(
        format!("{refused:?}").contains("Unsupported"),
        "{refused:?}"
    );
}

/// The crafted streams committed for the integration tests, by the seed each is named for:
/// with the encoder-made ones they reach every coding tool (`tests/decode.rs` checks it).
pub(crate) const COMMITTED: [u64; 10] = [76, 83, 85, 122, 134, 144, 187, 195, 205, 217];

/// Writes the committed streams into the folder `AV1_CRAFTED` names, each as its temporal
/// units one after another; `tests/files/make.sh` runs this.
#[test]
#[ignore = "writes the committed test streams"]
fn write_committed_streams() {
    let Ok(dir) = std::env::var("AV1_CRAFTED") else {
        return;
    };
    for seed in COMMITTED {
        let config = Config::random(seed, SIZES[seed as usize % SIZES.len()]);
        let crafted = craft(&config);
        assert!(crafted.conformant, "seed {seed}");
        std::fs::write(format!("{dir}/crafted-{seed}.obu"), crafted.units.concat()).unwrap();
    }
}

/// Writes crafted streams as IVF files for other decoders to check: `AV1_CRAFT_DIR` names the
/// folder, `AV1_CRAFT_SEEDS` the seeds as `FROM..TO`.
#[test]
#[ignore = "writes files for comparing with another decoder"]
fn write_crafted_streams() {
    let Ok(dir) = std::env::var("AV1_CRAFT_DIR") else {
        return;
    };
    let seeds = std::env::var("AV1_CRAFT_SEEDS").unwrap_or_else(|_| "0..20".into());
    let (from, to) = seeds.split_once("..").unwrap();
    for seed in from.parse::<u64>().unwrap()..to.parse().unwrap() {
        let config = Config::random(seed, SIZES[seed as usize % SIZES.len()]);
        let crafted = craft(&config);
        if !crafted.conformant {
            // Left out: its transforms leave the range a conformant stream keeps.
            std::fs::write(format!("{dir}/craft{seed}.txt"), "not conformant\n").unwrap();
            let _ = std::fs::remove_file(format!("{dir}/craft{seed}.ivf"));
            continue;
        }
        std::fs::write(
            format!("{dir}/craft{seed}.ivf"),
            ivf(&config, &crafted.units),
        )
        .unwrap();
        let about = format!("{config:?}\n{:#?}\n", crafted.specs);
        std::fs::write(format!("{dir}/craft{seed}.txt"), about).unwrap();
    }
}

/// The units in an IVF file.
pub(crate) fn ivf(config: &Config, units: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"DKIF\0\0\x20\0AV01".to_vec();
    let [w, h] = config.seq.size;
    out.extend((w as u16).to_le_bytes());
    out.extend((h as u16).to_le_bytes());
    out.extend(25u32.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend((units.len() as u32).to_le_bytes());
    out.extend(0u32.to_le_bytes());
    for (i, unit) in units.iter().enumerate() {
        out.extend((unit.len() as u32).to_le_bytes());
        out.extend((i as u64).to_le_bytes());
        out.extend(unit);
    }
    out
}
