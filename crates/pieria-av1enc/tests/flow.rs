//! Preset 5 codes an inter frame on several threads as one flow of jobs, each started as
//! soon as what it reads is there, where one thread takes the steps in turn: both must give
//! the same stream and reconstruction, whatever the frame's size, bit depth, tiles and
//! filters, and refuse the same pictures.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{encode_gop, moving, tiled_gop};
use pieria_av1enc::{Picture, Preset, Settings};
use pieria_core::{Error, Threads};

/// `name` coded on 1, 2, 3, 4 and 16 threads, twice on the last: a flow's jobs come in
/// another order each time.
fn same(name: &str, settings: Settings, tiles: &str, tools: &str) {
    let raw = moving(name, settings, 3);
    let coded = |threads| {
        let gop = tiled_gop(settings, 10, tiles, tools)
            .with_preset(Preset::new(5))
            .with_threads(Threads::new(threads));
        encode_gop(gop, &raw, settings)
    };
    let one = coded(1);
    for threads in [2, 3, 4, 16, 16] {
        let same = coded(threads) == one;
        assert!(same, "{name} {settings:?} {tiles} {tools} on {threads}");
    }
}

#[test]
fn a_flow_codes_what_the_steps_in_turn_do() {
    // Sizes that end at a superblock's edge, just past one and in the middle of one, odd
    // ones among them, and frames of one superblock row or column.
    let sizes = [(256, 192), (264, 200), (131, 77), (64, 330), (330, 50)];
    for (n, (width, height)) in sizes.into_iter().enumerate() {
        for (name, quantizer) in [("zoom", 60), ("noise", 40), ("pan", 180)] {
            let settings = Settings {
                width,
                height,
                bit_depth: if n % 2 == 0 { 8 } else { 10 },
                quantizer,
            };
            let tools = ["deblock,cdef", "deblock", "cdef", "none"][(n + quantizer as usize) % 4];
            for tiles in ["-", "u:1:1:carry"] {
                same(name, settings, tiles, tools);
            }
        }
    }
}

#[test]
fn a_flow_refuses_a_picture_with_samples_past_its_depth() {
    let settings = Settings {
        width: 200,
        height: 136,
        bit_depth: 10,
        quantizer: 100,
    };
    for threads in [1, 4] {
        let mut gop = tiled_gop(settings, 10, "-", "deblock,cdef")
            .with_preset(Preset::new(5))
            .with_threads(Threads::new(threads));
        let y = vec![500; 200 * 136];
        // The last sample of the last superblock.
        let mut bad = y.clone();
        bad[200 * 136 - 1] = 1024;
        let chroma = vec![512; 100 * 68];
        let picture = |y| Picture {
            y,
            u: &chroma,
            v: &chroma,
        };
        gop.encode(&picture(&y)).unwrap();
        let good = gop.clone().encode(&picture(&y)).unwrap();
        let refused = gop.encode(&picture(&bad));
        assert!(
            matches!(refused, Err(Error::Invalid { .. })),
            "{threads} threads"
        );
        // Too few samples are refused too, and the next picture is coded as if neither had
        // been given.
        assert!(gop.encode(&picture(&y[1..])).is_err());
        assert!(gop.encode(&picture(&y)).unwrap().data == good.data);
    }
}
