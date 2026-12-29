//! What the writer writes: read back here, and by libvpx for `tests/files` (`make.sh` there).

use super::*;
use crate::boolean::BoolDecoder;

/// What a crafted stream holds.
#[derive(Clone, Copy)]
struct Kind {
    name: &'static str,
    /// The versions of the format its frames are in, one a stream.
    versions: [u8; 2],
    /// Whether macroblocks are in segments.
    segments: bool,
    /// Whether key frames change the size.
    resize: bool,
}

/// The streams of `tests/files`: every tool at random, with six taps (version 0), two (1 and 2) and
/// chroma from whole samples (3), in segments, and changing size.
const KINDS: [Kind; 5] = [
    Kind {
        name: "six",
        versions: [0; 2],
        segments: false,
        resize: false,
    },
    Kind {
        name: "two",
        versions: [1, 2],
        segments: false,
        resize: false,
    },
    Kind {
        name: "whole",
        versions: [3; 2],
        segments: false,
        resize: false,
    },
    Kind {
        name: "segments",
        versions: [0, 1],
        segments: true,
        resize: false,
    },
    Kind {
        name: "resize",
        versions: [0, 3],
        segments: true,
        resize: true,
    },
];

/// The frames of a crafted stream.
const FRAMES: usize = 10;

/// Stream `i` of a kind.
fn stream(kind: Kind, i: usize) -> Vec<Vec<u8>> {
    let mut c = Crafter::new(1 + i as u64);
    let mut size = [c.rng.below(50) + 1, c.rng.below(50) + 1];
    for frame in 0..FRAMES {
        c.taste = Taste {
            modes: c.rng.below(60),
            mvs: c.rng.below(20),
            tokens: c.rng.below(4),
            end: c.rng.below(100),
        };
        let key = frame % 5 == 0;
        if key && kind.resize {
            size = [c.rng.below(50) + 1, c.rng.below(50) + 1];
        }
        let mut rng = c.rng.fork();
        let mut plan = Plan::random(&mut rng, key, size);
        plan.version = kind.versions[i % 2];
        plan.shown = key || c.rng.percent(80);
        if !kind.segments {
            plan.segments = None;
        }
        // No frame is copied by the value the format gives no meaning, which libvpx refuses.
        let given = |copy: Option<u32>| copy.map(|copy| copy % 3);
        (plan.golden, plan.altref) = (given(plan.golden), given(plan.altref));
        c.frame(&plan);
    }
    c.chunks
}

/// The chunks as an IVF file.
fn ivf(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"DKIF\0\0\x20\0VP80".to_vec();
    // The first frame's size, from its header.
    out.extend(&chunks[0][6..10]);
    for v in [24, 1, chunks.len() as u32, 0] {
        out.extend(v.to_le_bytes());
    }
    for (i, chunk) in chunks.iter().enumerate() {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend((i as u64).to_le_bytes());
        out.extend(chunk);
    }
    out
}

#[test]
fn the_crafted_files_are_what_the_writer_writes() {
    let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for kind in KINDS {
        for i in 0..4 {
            let name = format!("crafted-{}-{}.ivf", kind.name, i + 1);
            let file = ivf(&stream(kind, i));
            // `make.sh` asks for them.
            if let Some(folder) = std::env::var_os("PIERIA_VP8_CRAFT") {
                std::fs::write(std::path::Path::new(&folder).join(&name), file).unwrap();
                continue;
            }
            let kept = std::fs::read(files.join(&name)).unwrap();
            assert!(kept == file, "{name} differs");
        }
    }
}

#[test]
fn what_is_written_is_read_back() {
    let mut writer = Writer::new(Rng::new(3), Taste::default());
    let mut rng = Rng::new(4);
    let wanted: Vec<_> = (0..5000)
        .map(|_| (rng.below(255) as u8 + 1, rng.below(5) == 0))
        .collect();
    for &(p, bit) in &wanted {
        writer.put(p, bit);
    }
    let data = writer.finish();
    let mut reader = BoolDecoder::new(&data);
    for (i, &(p, bit)) in wanted.iter().enumerate() {
        assert_eq!(reader.read(p), bit, "bit {i}");
    }
    assert!(!reader.overrun());
}
