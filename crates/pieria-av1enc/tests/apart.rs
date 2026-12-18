//! Preset 5 searches an inter frame's superblocks apart, on any thread, and tries blocks
//! again as intra blocks afterwards: frames of several superblock rows and columns, of
//! moving patterns and of noise no inter block predicts, must code to the same stream and
//! reconstruction on any number of threads, with and without tiles. (`tests/fast.rs` holds
//! streams to what a black-box decoder made of them.)

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{encode_gop, moving, tiled_gop};
use pieria_av1enc::{Preset, Settings};
use pieria_core::Threads;

#[test]
fn superblocks_searched_apart_code_the_same_on_any_number_of_threads() {
    for (name, quantizer) in [("pan", 90), ("zoom", 150), ("noise", 40)] {
        for tiles in ["-", "u:1:1"] {
            let settings = Settings {
                width: 264,
                height: 200,
                bit_depth: 8,
                quantizer,
            };
            let raw = moving(name, settings, 4);
            let coded = |threads| {
                let gop = tiled_gop(settings, 10, tiles, "deblock")
                    .with_preset(Preset::new(5))
                    .with_threads(Threads::new(threads));
                encode_gop(gop, &raw, settings)
            };
            let one = coded(1);
            for threads in [2, 5, 16] {
                assert!(coded(threads) == one, "{name} {tiles} on {threads} threads");
            }
        }
    }
}
