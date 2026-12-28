#![cfg(test)]

use pieria_core::Limits;
use pieria_headers::vp9::{FrameHeader, SWITCHABLE};

use super::chooser::Rng;
use super::{Crafter, plan};
use crate::Decoder;

/// Decodes the stream `c` wrote and checks every frame shown is the one `c` reconstructed.
/// With `PIERIA_VP9_CRAFT` set to a folder, writes the stream there as `name.ivf`, for
/// other decoders.
fn check(c: &Crafter, name: &str, size: [u32; 2]) {
    let mut decoder = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    for chunk in &c.chunks {
        let mut sink = |f: &crate::Frame<'_>| {
            frames.push(f.data.to_vec());
            Ok(())
        };
        decoder.push(chunk, &mut sink).unwrap();
    }
    assert_eq!(frames.len(), c.shown.len(), "{name}: {:?}", decoder.stats());
    for (i, (decoded, crafted)) in frames.iter().zip(&c.shown).enumerate() {
        assert!(decoded == crafted, "{name}: frame {i} differs");
    }
    assert_eq!(decoder.stats().dropped_frames, 0);
    if let Ok(folder) = std::env::var("PIERIA_VP9_CRAFT") {
        std::fs::write(format!("{folder}/{name}.ivf"), c.ivf(size)).unwrap();
    }
}

/// What a random stream may hold.
#[derive(Debug, Clone, Copy)]
struct Kind {
    size: [u32; 2],
    bit_depth: u8,
    frames: usize,
    /// Frames of other sizes, predicted from scaled references.
    resize: bool,
    /// Segments, and whether one may have the skip feature.
    segments: bool,
    skip_feature: bool,
    /// Tile columns and rows, as base 2 logarithms.
    tiles: [u8; 2],
    /// The largest `base_q_idx`.
    max_q: u32,
}

const PLAIN: Kind = Kind {
    size: [64, 64],
    bit_depth: 8,
    frames: 6,
    resize: false,
    segments: false,
    skip_feature: false,
    tiles: [0, 0],
    max_q: 60,
};

/// Random segmentation parameters.
fn segmentation(h: &mut FrameHeader, rng: &mut Rng, kind: Kind) {
    let independent = h.intra() || h.error_resilient_mode;
    let seg = &mut h.segmentation;
    seg.enabled = kind.segments && rng.chance(80);
    if !seg.enabled {
        return;
    }
    seg.update_map = independent || rng.chance(60);
    seg.tree_probs = [255; 7];
    seg.pred_probs = [255; 3];
    if seg.update_map {
        for p in &mut seg.tree_probs {
            *p = if rng.chance(20) {
                255
            } else {
                1 + rng.below(254) as u8
            };
        }
        seg.temporal_update = rng.chance(50);
        if seg.temporal_update {
            for p in &mut seg.pred_probs {
                *p = if rng.chance(20) {
                    255
                } else {
                    1 + rng.below(254) as u8
                };
            }
        }
    }
    seg.update_data = independent || rng.chance(50);
    if !seg.update_data {
        return;
    }
    seg.abs_or_delta_update = rng.chance(40);
    let absolute = seg.abs_or_delta_update;
    for (enabled, data) in seg.feature_enabled.iter_mut().zip(&mut seg.feature_data) {
        let signed = |rng: &mut Rng, most: u32| rng.below(2 * most + 1) as i16 - most as i16;
        *enabled = [rng.chance(50), rng.chance(50), rng.chance(30), false];
        enabled[3] = kind.skip_feature && rng.chance(30);
        *data = [
            if absolute {
                rng.below(kind.max_q + 1) as i16
            } else {
                signed(rng, 30)
            },
            if absolute {
                rng.below(64) as i16
            } else {
                signed(rng, 20)
            },
            rng.below(4) as i16,
            0,
        ];
        for (data, enabled) in data.iter_mut().zip(*enabled) {
            if !enabled {
                *data = 0;
            }
        }
    }
}

/// A random header for the next frame of a stream of `kind`; `first` for its first frame.
fn random_plan(
    rng: &mut Rng,
    kind: Kind,
    first: bool,
    sizes: &[Option<[u32; 2]>; 8],
) -> FrameHeader {
    let mut h = plan(kind.size, kind.bit_depth);
    h.color.color_space = 1;
    h.key_frame = first || rng.chance(6);
    h.error_resilient_mode = rng.chance(15);
    h.show_frame = first || rng.chance(75);
    h.intra_only = !h.key_frame && !h.show_frame && rng.chance(50);
    if !h.key_frame {
        h.refresh_frame_flags = rng.below(256) as u8;
        h.ref_frame_idx = [0; 3].map(|_| rng.below(8) as u8);
        h.reset_frame_context = if h.error_resilient_mode {
            0
        } else {
            rng.below(4) as u8
        };
    }
    if !h.intra() {
        h.ref_frame_sign_bias = [false, rng.chance(50), rng.chance(50), rng.chance(50)];
        h.allow_high_precision_mv = rng.chance(50);
        h.interpolation_filter = [0, 1, 2, 3, SWITCHABLE, SWITCHABLE][rng.below(6) as usize];
        if kind.resize && rng.chance(60) {
            // A size every reference chosen may be scaled to (7.2.5), if one comes up.
            for _ in 0..20 {
                let size =
                    [0, 1].map(|i| (kind.size[i] / 2 + rng.below(kind.size[i] * 3 / 2)).max(1));
                let fits = h.ref_frame_idx.iter().all(|&i| {
                    let [rw, rh] = sizes[usize::from(i)].unwrap();
                    let [w, hh] = size;
                    2 * w >= rw && 2 * hh >= rh && w <= 16 * rw && hh <= 16 * rh
                });
                if fits {
                    h.size = size;
                    break;
                }
            }
            if h.size == kind.size {
                h.size = sizes[usize::from(h.ref_frame_idx[0])].unwrap();
                h.ref_frame_idx = [h.ref_frame_idx[0]; 3];
            }
        } else {
            // Of the size of its first reference, and predicted from frames of that size.
            h.size = sizes[usize::from(h.ref_frame_idx[0])].unwrap();
            for i in 1..3 {
                if sizes[usize::from(h.ref_frame_idx[i])] != Some(h.size) {
                    h.ref_frame_idx[i] = h.ref_frame_idx[0];
                }
            }
        }
    }
    if !h.error_resilient_mode {
        h.refresh_frame_context = rng.chance(80);
        h.frame_parallel_decoding_mode = rng.chance(30);
    }
    h.coded_frame_context_idx = rng.below(4) as u8;
    h.loop_filter.level = if rng.chance(15) {
        0
    } else {
        rng.below(64) as u8
    };
    h.loop_filter.sharpness = rng.below(8) as u8;
    h.loop_filter.delta_enabled = rng.chance(60);
    h.loop_filter.delta_update = h.loop_filter.delta_enabled && rng.chance(60);
    h.loop_filter.ref_deltas = [0; 4].map(|_| rng.below(41) as i8 - 20);
    h.loop_filter.mode_deltas = [0; 2].map(|_| rng.below(41) as i8 - 20);
    let q = &mut h.quantization;
    q.base_q_idx = if rng.chance(12) {
        0
    } else {
        rng.below(kind.max_q + 1) as u8
    };
    if rng.chance(40) && q.base_q_idx > 0 {
        q.delta_q_y_dc = rng.below(11) as i8 - 5;
        q.delta_q_uv_dc = rng.below(11) as i8 - 5;
        q.delta_q_uv_ac = rng.below(11) as i8 - 5;
    }
    segmentation(&mut h, rng, kind);
    // As many tile columns as the width allows, up to the kind's.
    let sb_cols = h.size[0].div_ceil(64);
    let mut most = 0;
    while (sb_cols >> (most + 1)) >= 4 {
        most += 1;
    }
    h.tile_cols_log2 = kind.tiles[0].min(most);
    h.tile_rows_log2 = if kind.tiles[1] > 0 {
        rng.below(u32::from(kind.tiles[1]) + 1) as u8
    } else {
        0
    };
    h
}

/// A stream of `kind`, its frames planned and their symbols chosen from `seed`.
fn random_stream(seed: u64, kind: Kind) -> Crafter {
    let mut c = Crafter::new(seed);
    c.taste.whole_8x8 = kind.skip_feature;
    let mut rng = Rng(seed ^ 0x5DEE_CE66D);
    let mut sizes = [None; 8];
    for i in 0..kind.frames {
        if i > 0 && rng.chance(10) {
            let slot = rng.below(8) as u8;
            c.show_existing(if kind.bit_depth > 8 { 2 } else { 0 }, slot);
            continue;
        }
        let h = random_plan(&mut rng, kind, i == 0, &sizes);
        c.frame(&h);
        let flags = if h.key_frame {
            0xFF
        } else {
            h.refresh_frame_flags
        };
        for (slot, size) in sizes.iter_mut().enumerate() {
            if flags & (1 << slot) != 0 {
                *size = Some(h.size);
            }
        }
    }
    c
}

/// The kinds of stream the tests write, each with a name.
fn kinds() -> Vec<(&'static str, Kind)> {
    vec![
        ("plain", PLAIN),
        (
            "odd",
            Kind {
                size: [70, 38],
                ..PLAIN
            },
        ),
        (
            "tiny",
            Kind {
                size: [1, 1],
                frames: 8,
                ..PLAIN
            },
        ),
        (
            "narrow",
            Kind {
                size: [9, 130],
                ..PLAIN
            },
        ),
        (
            "resize",
            Kind {
                size: [96, 72],
                resize: true,
                frames: 8,
                ..PLAIN
            },
        ),
        (
            "segments",
            Kind {
                size: [136, 72],
                segments: true,
                frames: 8,
                ..PLAIN
            },
        ),
        (
            "skips",
            Kind {
                size: [72, 136],
                segments: true,
                skip_feature: true,
                frames: 8,
                ..PLAIN
            },
        ),
        (
            "tiles",
            Kind {
                size: [520, 72],
                tiles: [1, 2],
                frames: 4,
                ..PLAIN
            },
        ),
        (
            "ten",
            Kind {
                bit_depth: 10,
                segments: true,
                ..PLAIN
            },
        ),
        (
            "twelve",
            Kind {
                bit_depth: 12,
                size: [72, 72],
                resize: true,
                ..PLAIN
            },
        ),
        (
            "fine",
            Kind {
                max_q: 10,
                size: [128, 64],
                ..PLAIN
            },
        ),
    ]
}

#[test]
fn a_decoder_finds_the_frames_each_crafted_stream_was_written_from() {
    // More seeds, for the streams compared with other decoders.
    let seeds = std::env::var("PIERIA_VP9_SEEDS").map_or(3, |n| n.parse().unwrap());
    for (name, kind) in kinds() {
        for seed in 1..=seeds {
            let c = random_stream(seed, kind);
            check(&c, &format!("{name}-{seed}"), kind.size);
        }
    }
}

#[test]
fn a_stream_may_start_at_an_intra_only_frame() {
    let mut c = Crafter::new(5);
    let mut first = plan([64, 64], 8);
    first.color.color_space = 1;
    first.key_frame = false;
    first.show_frame = false;
    first.intra_only = true;
    first.refresh_frame_flags = 0b111;
    c.frame(&first);
    c.show_existing(0, 1);
    let mut inter = first.clone();
    inter.intra_only = false;
    inter.show_frame = true;
    inter.ref_frame_idx = [2, 0, 1];
    inter.refresh_frame_flags = 0b1000;
    c.frame(&inter);
    check(&c, "intra-start", [64, 64]);
    assert_eq!(c.shown.len(), 2);

    // A frame after it that names a slot it didn't fill is dropped, with those after it.
    let mut decoder = Decoder::new(&Limits::default());
    let mut sink = |_: &crate::Frame<'_>| Ok(());
    decoder.push(&c.chunks[0], &mut sink).unwrap();
    let mut stray = Crafter::new(6);
    stray.frame(&plan([64, 64], 8));
    inter.ref_frame_idx = [2, 0, 7];
    stray.frame(&inter);
    decoder.push(&stray.chunks[1], &mut sink).unwrap();
    decoder.push(&c.chunks[2], &mut sink).unwrap();
    assert_eq!(decoder.stats().dropped_frames, 2);
    assert_eq!(decoder.stats().frames, 0);
}
