//! Decodes the test files `tests/files/make.sh` makes, raw and from Matroska, and checks each
//! against what ffmpeg's decoder made of it (`reference.txt`), sample for sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_truehd::{Decoder, Speaker};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// A file's access units, from a raw stream or a Matroska track: each block whole, as the
/// container hands it out.
fn packets(name: &str) -> Vec<Vec<u8>> {
    let path = folder().join(name);
    if name.ends_with(".thd") {
        return vec![std::fs::read(path).unwrap()];
    }
    let file = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "A_TRUEHD");
    let mut packets = Vec::new();
    pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
        packets.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    packets
}

/// What decoding a file gave: channels, rate, samples per channel and the hash `reference.py`
/// takes, of the samples interleaved, shifted up to 32 bits, as little-endian bytes.
fn decode(name: &str) -> (usize, u32, usize, u64, Vec<Speaker>) {
    let mut decoder = Decoder::new();
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    let (mut channels, mut rate, mut samples) = (0, 0, 0);
    let mut speakers = Vec::new();
    for packet in packets(name) {
        let mut rest = packet.as_slice();
        while !rest.is_empty() {
            let (frame, used) = decoder.decode(rest).unwrap();
            let b = frame.block;
            (channels, rate) = (usize::from(b.channels), b.sample_rate);
            speakers = frame.speakers.to_vec();
            for i in 0..b.len {
                for c in 0..channels {
                    for byte in (b.samples[c * b.len + i] << 8).to_le_bytes() {
                        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
                    }
                }
            }
            samples += b.len;
            rest = &rest[used..];
        }
    }
    (channels, rate, samples, hash, speakers)
}

#[test]
fn decodes_every_file_as_ffmpeg_does() {
    let text = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    let mut files = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let (channels, rate, samples, hash, _) = decode(f[0]);
        let expected = (
            f[1].parse::<usize>().unwrap(),
            f[2].parse::<u32>().unwrap(),
            f[3].parse::<usize>().unwrap(),
            u64::from_str_radix(f[4], 16).unwrap(),
        );
        assert_eq!((channels, rate, samples, hash), expected, "{}", f[0]);
        files += 1;
    }
    assert_eq!(files, 5);
}

#[test]
fn names_the_speakers_of_each_presentation() {
    use Speaker::{C, L, Lfe, Ls, R, Rs};
    assert_eq!(decode("surround24.thd").4, [L, R, C, Lfe, Ls, Rs]);
    assert_eq!(decode("stereo16.thd").4, [L, R]);
    assert_eq!(decode("mono44.thd").4, [C]);
}
