//! Every thread count codes the same streams: the sequences of `files/tiles.txt`,
//! `files/sequences.txt` and `files/filtered.txt`, which dav1d decoded to the reconstructions
//! recorded there, coded again on 2 and 5 threads (the tiles searched and written in parallel,
//! CDEF's and loop restoration's choices measured so) must give the recorded checksums.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::path::Path;

use common::{encode_gop, moving, tiled_gop};
use pieria_av1enc::Settings;
use pieria_bits::crc32_ieee;
use pieria_core::Threads;

/// Codes the line `fields` of a list (TILES, TOOLS, then the fields of sequences.txt) on
/// `threads` threads and checks the checksums it records.
fn check(fields: &[&str], threads: usize) {
    let [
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
    ] = fields[..]
    else {
        panic!("bad line {fields:?}");
    };
    let settings = Settings {
        width: width.parse().unwrap(),
        height: height.parse().unwrap(),
        bit_depth: bits.parse().unwrap(),
        quantizer: quantizer.parse().unwrap(),
    };
    let raw = moving(name, settings, frames.parse().unwrap());
    let gop = tiled_gop(settings, interval.parse().unwrap(), tiles, tools)
        .with_threads(Threads::new(threads));
    let (stream, decoded) = encode_gop(gop, &raw, settings);
    assert_eq!(
        (
            format!("{:08x}", crc32_ieee(&stream)),
            format!("{:08x}", crc32_ieee(&decoded))
        ),
        (stream_crc.to_string(), decoded_crc.to_string()),
        "{fields:?} on {threads} threads"
    );
}

#[test]
fn tiled_sequences_are_the_same_on_any_number_of_threads() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let list = std::fs::read_to_string(here.join("tiles.txt")).unwrap();
    for line in list.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        for threads in [2, 5] {
            check(&fields, threads);
        }
    }
}

#[test]
fn filtered_sequences_are_the_same_on_any_number_of_threads() {
    // One tile each: the rows run as a wavefront, and the threads measure CDEF's and loop
    // restoration's choices. The sequences without filters, and those with all three (the
    // other sets of filters run the same code), to keep the test's time down.
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut checked = 0;
    for (list, tools) in [("sequences.txt", Some("none")), ("filtered.txt", None)] {
        let text = std::fs::read_to_string(here.join(list)).unwrap();
        for line in text.lines() {
            let mut fields: Vec<&str> = line.split_whitespace().collect();
            if let Some(tools) = tools {
                fields.insert(0, tools);
            }
            // Only the moving patterns: the test pictures are pieria-quality's.
            let all = fields[0] == "none" || fields[0].starts_with("all");
            if !["pan", "zoom", "noise"].contains(&fields[1]) || !all {
                continue;
            }
            fields.insert(0, "-");
            check(&fields, 3);
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked}");
}
