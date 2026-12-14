//! The faster presets against a black-box decoder: `files/make.sh` ran dav1d on sequences coded
//! at presets 1 to 4, with and without tiles, filters and a target bit rate, and recorded
//! checksums of each stream and of the frames decoded in `files/presets.txt`. The streams must
//! still be the same on one thread and on several, and the reconstructions must be the
//! decoded frames, bit for bit.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::path::Path;

use common::{encode_gop, moving, tiled_gop};
use pieria_av1enc::{Preset, Settings};
use pieria_bits::crc32_ieee;
use pieria_core::Threads;

#[test]
fn every_preset_matches_the_black_box_decoder_on_any_number_of_threads() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let list = std::fs::read_to_string(here.join("presets.txt")).unwrap();
    let mut checked = 0;
    for line in list.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [
            preset,
            tiles,
            tools,
            name,
            width,
            height,
            bits,
            quantizer,
            interval,
            frames,
            stream_crc,
            decoded_crc,
        ] = f[..]
        else {
            panic!("bad line {line:?}");
        };
        let settings = Settings {
            width: width.parse().unwrap(),
            height: height.parse().unwrap(),
            bit_depth: bits.parse().unwrap(),
            quantizer: quantizer.parse().unwrap(),
        };
        let raw = moving(name, settings, frames.parse().unwrap());
        for threads in [1, 3] {
            let gop = tiled_gop(settings, interval.parse().unwrap(), tiles, tools)
                .with_preset(Preset::new(preset.parse().unwrap()))
                .with_threads(Threads::new(threads));
            let (stream, decoded) = encode_gop(gop, &raw, settings);
            assert_eq!(
                format!("{:08x}", crc32_ieee(&stream)),
                stream_crc,
                "{line} on {threads} threads: the stream changed, so run tests/files/make.sh to \
                 check it against the decoder again"
            );
            assert_eq!(
                format!("{:08x}", crc32_ieee(&decoded)),
                decoded_crc,
                "{line}: the reconstruction differs from the decoder's output"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 4 * 5);
}

#[test]
fn faster_presets_cost_little_in_size() {
    // The faster presets drop the choices that gained least: a moving pattern takes at most a
    // quarter more bytes at each of them than at the slowest.
    let settings = Settings {
        width: 128,
        height: 96,
        bit_depth: 8,
        quantizer: 120,
    };
    let raw = moving("pan", settings, 4);
    let size = |p: u8| {
        let gop = tiled_gop(settings, 10, "-", "all").with_preset(Preset::new(p));
        encode_gop(gop, &raw, settings).0.len()
    };
    let slowest = size(0);
    for p in 1..=4 {
        assert!(
            size(p) * 4 <= slowest * 5,
            "preset {p}: {} vs {slowest}",
            size(p)
        );
    }
}
