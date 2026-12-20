//! On several threads a frame's tiles are written in two steps: every thread finds the
//! symbols of superblock rows, and each tile's arithmetic coder takes its rows in order. One
//! thread writes each tile straight through. Frames of several superblock rows and columns
//! must code to the same stream and reconstruction either way, with and without tiles, CDFs
//! carried from frame to frame, and every in-loop filter's syntax. (`tests/fast.rs`,
//! `tests/presets.rs` and `tests/tiles.rs` hold streams to what a black-box decoder made of
//! them.)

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
fn tiles_written_in_two_steps_are_the_tiles_written_through() {
    // 6 superblocks by 4, the last of each cut by the frame's edge.
    let cases = [
        ("pan", 5, 60, "-", "all"),
        ("zoom", 5, 110, "u:1:1", "deblock,cdef"),
        ("noise", 5, 40, "s:2,4:4:carry", "all"),
        ("pan", 4, 90, "u:1:1:carry", "restoration"),
    ];
    for (name, preset, quantizer, tiles, tools) in cases {
        let settings = Settings {
            width: 330,
            height: 200,
            bit_depth: if quantizer == 110 { 10 } else { 8 },
            quantizer,
        };
        let raw = moving(name, settings, 2);
        let coded = |threads| {
            let gop = tiled_gop(settings, 10, tiles, tools)
                .with_preset(Preset::new(preset))
                .with_threads(Threads::new(threads));
            encode_gop(gop, &raw, settings)
        };
        let through = coded(1);
        assert!(through.0.len() > 1000, "{name}: {} bytes", through.0.len());
        for threads in [2, 5] {
            let case = format!("{name} preset {preset} {tiles} {tools} on {threads} threads");
            assert!(coded(threads) == through, "{case}");
        }
    }
}
