//! Decodes the test vectors of RFC 8251 (fetched by `tests/vectors/fetch.sh`) and checks each
//! with the RFC's quality metric against the reference decoder's output, at 48 kHz in stereo
//! and in mono, as RFC 6716's `run_vectors.sh` does; and checks every packet's final range
//! against the encoder's, which makes the range coding exact.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::print_stderr,
    reason = "a test stops at the first surprise and reports its measures"
)]

mod compare;

use std::path::{Path, PathBuf};

use pieria_opus::Decoder;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/opus_newvectors")
}

/// The packets of an opus_demo bit stream, each with the encoder's final range.
fn packets(n: u32) -> Vec<(Vec<u8>, u32)> {
    let data = std::fs::read(dir().join(format!("testvector{n:02}.bit"))).unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let len = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let range = u32::from_be_bytes(data[at + 4..at + 8].try_into().unwrap());
        at += 8;
        out.push((data[at..at + len].to_vec(), range));
        at += len;
    }
    out
}

fn pcm16(path: &Path) -> Vec<i16> {
    let data = std::fs::read(path).unwrap();
    data.as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect()
}

/// Decodes vector `n` to `channels` channels as 16-bit samples, as opus_demo writes them, and
/// counts the packets whose final range differs from the encoder's.
fn decode(n: u32, channels: u8) -> (Vec<i16>, usize) {
    let mut decoder = Decoder::new(channels).unwrap();
    let mut out = Vec::new();
    let mut wrong = 0;
    let mut interleaved = Vec::new();
    for (packet, range) in packets(n) {
        let block = if packet.is_empty() {
            decoder.conceal(960)
        } else {
            decoder.decode(&packet).unwrap()
        };
        block.interleave(&mut interleaved);
        if !packet.is_empty() && decoder.final_range() != range {
            wrong += 1;
        }
        out.extend(
            interleaved
                .drain(..)
                .map(|s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16),
        );
    }
    (out, wrong)
}

fn check(n: u32) {
    let (stereo, wrong) = decode(n, 2);
    assert_eq!(wrong, 0, "vector {n}: packets whose final range differs");
    let reference = pcm16(&dir().join(format!("testvector{n:02}.dec")));
    let q = compare::quality(&reference, &stereo, 2).unwrap();
    let (mono, _) = decode(n, 1);
    let reference_m = pcm16(&dir().join(format!("testvector{n:02}m.dec")));
    let qm = compare::quality(&reference_m, &mono, 1).unwrap();
    eprintln!("vector {n:02}: stereo quality {q:.1} %, mono quality {qm:.1} %");
    assert!(q >= 0.0, "vector {n} fails in stereo: {q}");
    assert!(qm >= 0.0, "vector {n} fails in mono: {qm}");
}

#[test]
#[ignore = "needs the RFC 8251 vectors: run tests/vectors/fetch.sh"]
fn celt_vectors() {
    for n in [1, 7, 11] {
        check(n);
    }
}

#[test]
#[ignore = "needs the RFC 8251 vectors: run tests/vectors/fetch.sh"]
fn silk_vectors() {
    for n in [2, 3, 4] {
        check(n);
    }
}

#[test]
#[ignore = "needs the RFC 8251 vectors: run tests/vectors/fetch.sh"]
fn hybrid_and_mixed_vectors() {
    for n in [5, 6, 8, 9, 10, 12] {
        check(n);
    }
}
