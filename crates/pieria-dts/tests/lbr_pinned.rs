//! The decoder's output for DTS Express, pinned to its bits: a hash of every sample and of
//! whether each frame is complete, for each of the crate's committed LBR streams, so that a
//! change to the arithmetic, however small, shows here instead of drifting silently. A change
//! that means to change the output updates the hashes and says why
//! (`docs/decisions/dts-lbr.md` says how far from ffmpeg's decode the output may be).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_dts::Decoder;

/// Each committed LBR stream, its frames, and the FNV-1a hash of its decode: each frame's
/// samples, channel by channel, as little-endian bits, then a byte saying whether it is
/// complete.
const PINNED: [(&str, usize, u64); 15] = [
    ("lbr-bound.dtshd", 37, 0x4ca23e91e122f707),
    ("lbr-carried.dtshd", 53, 0xf2f087c11dcafd3f),
    ("lbr-cut.dtshd", 8, 0xa4a7dc3a4a002cc5),
    ("lbr-drift.dtshd", 91, 0xbff505a002a2caf8),
    ("lbr-edges.dtshd", 42, 0x97f9aa3118e44bd7),
    ("lbr-high.dtshd", 8, 0x6aa206bccc87c84b),
    ("lbr-low.dtshd", 45, 0x76a228e7f6532c9e),
    ("lbr-lpc.dtshd", 34, 0x3ed9063945397f80),
    ("lbr-noise.dtshd", 10, 0x757780ece425da1a),
    ("lbr-samples.dtshd", 11, 0x94b7947b5bedb542),
    ("lbr-second-24.dtshd", 6, 0x17e15f1d969f5127),
    ("lbr-second-32.dtshd", 6, 0x62fbbd22319ab223),
    ("lbr-second.dtshd", 55, 0x9c5c21a385231612),
    ("lbr-stereo.dtshd", 20, 0x13e0fa018a0a21a3),
    ("lbr-tonal.dtshd", 11, 0xc6db7d350884373f),
];

/// FNV-1a, 64 bits: written out here so that the hash doesn't depend on the standard library's
/// hasher, which may change between releases.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// The frames of a stream of `tests/files` and the hash of its decode through `Decoder`.
fn hash(name: &str) -> (usize, u64) {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join(name)).unwrap();
    let mut decoder = Decoder::default();
    let mut fnv = Fnv::new();
    let (mut frames, mut at) = (0, 0);
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        for c in 0..usize::from(frame.audio.channels) {
            for s in frame.audio.channel(c).unwrap() {
                fnv.write(&s.to_bits().to_le_bytes());
            }
        }
        fnv.write(&[u8::from(frame.complete)]);
        frames += 1;
        at += len;
    }
    (frames, fnv.0)
}

/// Every committed LBR stream decodes to the pinned bits, on every platform the tests run on.
#[test]
fn lbr_output_is_pinned_to_its_bits() {
    let now: Vec<_> = PINNED
        .iter()
        .map(|&(name, _, _)| (name, hash(name)))
        .collect();
    let table: String = now
        .iter()
        .map(|(name, (frames, hash))| format!("    (\"{name}\", {frames}, {hash:#018x}),\n"))
        .collect();
    for (&(name, frames, hash), (_, got)) in PINNED.iter().zip(&now) {
        assert_eq!((frames, hash), *got, "{name}; every stream now:\n{table}");
    }
}
