//! Decodes the lossless 32-bit integer test files `tests/files/int32.py` makes with WavPack's
//! own encoder, and the blocks it crafts from them, and checks them against their sources or,
//! for the crafted ones, `wvunpack`'s decode (`int32.txt`), sample for sample, on one thread
//! and on several.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::{Limits, Threads};
use pieria_wavpack::{Frame, Samples, each_frame, each_frame_threaded};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// Channels, samples per channel and the FNV-1a 64 hash of the samples, interleaved, as 32-bit
/// little-endian words.
#[derive(Debug, PartialEq, Eq)]
struct Summary {
    channels: u8,
    samples: usize,
    hash: u64,
}

impl Summary {
    fn new() -> Self {
        Self {
            channels: 0,
            samples: 0,
            hash: 0xCBF2_9CE4_8422_2325,
        }
    }

    fn add(&mut self, frame: &Frame<'_>) {
        assert!(
            matches!(frame.samples, Samples::Int(_)),
            "floats from an integer file"
        );
        let Samples::Int(b) = frame.samples else {
            return;
        };
        assert_eq!(b.bits_per_sample, 32);
        self.channels = b.channels;
        self.samples += b.len;
        for i in 0..b.len {
            for c in 0..usize::from(b.channels) {
                for byte in b.samples[c * b.len + i].to_le_bytes() {
                    self.hash = (self.hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
                }
            }
        }
    }
}

#[test]
fn int32_files_decode_to_their_sources() {
    let reference = std::fs::read_to_string(folder().join("int32.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let data = std::fs::read(folder().join(f[0])).unwrap();
        let expected = Summary {
            channels: f[1].parse().unwrap(),
            samples: f[2].parse().unwrap(),
            hash: u64::from_str_radix(f[3], 16).unwrap(),
        };
        let limits = Limits::default();
        for threads in [1, 3] {
            let mut summary = Summary::new();
            let add = |frame: &Frame<'_>| {
                summary.add(frame);
                Ok(ControlFlow::Continue(()))
            };
            let decoded = if threads == 1 {
                each_frame(data.as_slice(), &limits, add)
            } else {
                each_frame_threaded(data.as_slice(), &limits, Threads::new(threads), add)
            };
            decoded.map_err(|e| format!("{}: {e:?}", f[0])).unwrap();
            assert_eq!(summary, expected, "{} on {threads} threads", f[0]);
        }
        checked += 1;
    }
    assert_eq!(checked, 9);
}
