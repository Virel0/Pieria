//! Decodes interlaced H.264 streams: field pictures (PAFF), alone and among frames, crafted
//! from x264's encodes by the `fields` example, and MBAFF frames, x264's own and among field
//! pictures (`files/make.sh`), and compares every frame put out with what ffmpeg's decoder puts
//! out for it, as CRC-32s of NV12 pictures in output order, on one thread and on several.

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
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    match name.split_once('/') {
        Some(_) => crates.join(format!("{name}.h264")),
        None => crates.join(format!("pieria-h264/tests/files/{name}.h264")),
    }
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

#[test]
fn mbaff_frames_match_ffmpeg() {
    // x264's MBAFF frames, CABAC and CAVLC, and MBAFF frames among field pairs.
    for (name, pictures) in [("mbaff-cabac", 12), ("mbaff-cavlc", 12), ("mbaff-paff", 18)] {
        let stats = matches(name);
        assert_eq!((stats.pictures, stats.frames), (pictures, 12), "{name}");
    }
    // The GPU decoders' MBAFF stream, checked against the CRCs their tests use.
    let stats = matches("pieria-gpu/tests/files/mbaff-176x144");
    assert_eq!(stats.frames, 8);
}

#[test]
fn tall_interlaced_pictures_match_ffmpeg_on_every_thread_count() {
    // 24 macroblock rows, 12 pairs and 12 rows a field: on threads a worker lets go of rows
    // above its window and moves the rest down while later pictures read far below.
    for (name, pictures) in [("mbaff-tall", 8), ("paff-tall", 12)] {
        let stats = matches(name);
        assert_eq!((stats.pictures, stats.frames), (pictures, 8), "{name}");
    }
}

#[test]
fn a_damaged_mbaff_stream_decodes_the_same_on_every_thread_count() {
    // Every slice after the first picture cut in half: slices break off part way through
    // pairs, and the macroblocks no slice decoded are concealed. A pair half decoded keeps its
    // kind, frame or field, so the concealed macroblock covers the rest of the pair, whatever a
    // thread's buffers held before.
    let data = std::fs::read(file("mbaff-cavlc")).unwrap();
    let mut cut = Vec::new();
    for (n, unit) in annex_b(&data).into_iter().enumerate() {
        let keep = if n > 2 && unit[0] & 0x1F == 1 {
            unit.len() / 2
        } else {
            unit.len()
        };
        cut.extend_from_slice(&[0, 0, 0, 1]);
        cut.extend_from_slice(&unit[..keep]);
    }
    let path =
        std::env::temp_dir().join(format!("pieria-h264-mbaff-cut-{}.h264", std::process::id()));
    std::fs::write(&path, &cut).unwrap();
    let one = decode(&path, 1);
    let others: Vec<_> = [2, 3, 8].map(|t| decode(&path, t)).into();
    std::fs::remove_file(&path).unwrap();
    assert!(one.1.damaged_slices > 0 && one.1.concealed_macroblocks > 0);
    for many in others {
        assert_eq!(many, one);
    }
}
