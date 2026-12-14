//! Decodes interlaced H.264 streams: field pictures (PAFF), alone and among frames, crafted
//! from x264's encodes by the `fields` example (`files/make.sh`), and compares every frame put
//! out with what ffmpeg's decoder puts out for it, as CRC-32s of NV12 pictures in output order,
//! on one thread and on several.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_bits::crc32_ieee;
use pieria_core::{Limits, Threads};
use pieria_h264::{Frame, Stats, decode_threaded};
use pieria_headers::nal::annex_b;

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/files/{name}.h264"))
}

/// Each frame's CRC-32 and the stats of the stream at `path`, decoded on `threads` threads.
fn decode(path: &Path, threads: usize) -> (Vec<u32>, Stats) {
    let data = std::fs::read(path).unwrap();
    decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut crcs = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            crcs.push(crc32_ieee(f.data));
            Ok(())
        };
        for nal in annex_b(&data) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        (crcs, d.stats())
    })
    .unwrap()
}

/// The CRC-32s a `.crc` file beside a stream lists, one hex value a line.
fn expected(path: &Path) -> Vec<u32> {
    std::fs::read_to_string(path.with_extension("crc"))
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim(), 16).unwrap())
        .collect()
}

/// Checks that `name` decodes to ffmpeg's frames, cleanly, on every thread count.
fn matches(name: &str) -> Stats {
    let path = file(name);
    let (crcs, stats) = decode(&path, 1);
    assert_eq!(crcs, expected(&path), "{name}");
    assert_eq!(stats.damaged_slices, 0, "{name}");
    assert_eq!(stats.concealed_macroblocks, 0, "{name}");
    assert_eq!(stats.missing_references, 0, "{name}");
    for threads in [2, 3, 8] {
        assert_eq!(
            decode(&path, threads),
            (crcs.clone(), stats),
            "{name}: {threads}"
        );
    }
    stats
}

#[test]
fn field_pictures_match_ffmpeg() {
    // 12 frames of 24 fields each.
    for name in ["paff-fields", "paff-mixed"] {
        let stats = matches(name);
        assert_eq!(stats.frames, 12, "{name}");
    }
    assert_eq!(matches("paff-fields").pictures, 24);
    // Fields and frames by turns: 6 frames' two fields and 6 frames.
    assert_eq!(matches("paff-mixed").pictures, 18);
}

#[test]
fn an_unpaired_field_is_decoded_but_not_handed_on() {
    // 23 fields: the B frame whose second field is missing isn't put out, as ffmpeg doesn't
    // put it out, and nothing after it changes.
    let stats = matches("paff-unpaired");
    assert_eq!((stats.pictures, stats.frames), (23, 11));
}
