//! Decodes the test files `tests/files/make.sh` makes, and the frames `tests/files/crafted.py`
//! crafts, and checks them against what ffmpeg's and Apple's decoders made of them
//! (`reference.txt` and `crafted.txt`), sample for sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_alac::{Block, Config, Decoder};
use pieria_core::{Error, Limits};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// The FNV-1a 64 hash of samples as `reference.py` takes it: interleaved, each shifted up to 32
/// bits, as little-endian bytes.
#[derive(Debug, Default)]
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }

    fn block(&mut self, block: &Block<'_>) {
        let up = 32 - u32::from(block.bits_per_sample);
        for i in 0..block.len {
            for c in 0..usize::from(block.channels) {
                let s = block.samples[c * block.len + i] << up;
                for byte in s.to_le_bytes() {
                    self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
                }
            }
        }
    }
}

/// What decoding a file's ALAC track gave: channels, bit depth, samples per channel, the hash,
/// and how many frames were refused.
fn decode(name: &str) -> (u8, u8, usize, u64, usize) {
    let file = std::fs::File::open(folder().join(name)).unwrap();
    let limits = Limits::default();
    let (mut decoder, frames) = if name.ends_with(".mka") {
        let mkv = pieria_mkv::read(&file, &limits).unwrap();
        let track = &mkv.tracks[0];
        assert_eq!(track.codec_id, "A_ALAC");
        let mut frames = Vec::new();
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
            frames.push(f.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        let config = Config::parse(&track.codec_private).unwrap();
        (Decoder::new(config, limits), frames)
    } else {
        let movie = pieria_mp4::read(&file, &limits).unwrap();
        let track = &movie.tracks[0];
        let config = Config::from_atom(track.entries[0].atom(b"alac").unwrap()).unwrap();
        let mut frames = Vec::new();
        pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
            frames.push(s.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (Decoder::new(config, limits), frames)
    };
    let config = *decoder.config();
    let mut hash = Hash::new();
    let (mut samples, mut refused) = (0, 0);
    for frame in frames {
        match decoder.decode(&frame) {
            Ok(block) => {
                hash.block(&block);
                samples += block.len;
            }
            Err(Error::Invalid { .. }) => refused += 1,
            Err(e) => unreachable!("{name}: {e:?}"),
        }
    }
    (config.channels, config.bit_depth, samples, hash.0, refused)
}

#[test]
fn files_match_ffmpegs_and_apples_decoders() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let (channels, depth, samples, hash, refused) = decode(f[0]);
        assert_eq!(channels.to_string(), f[1], "{}", f[0]);
        assert_eq!(depth.to_string(), f[2], "{}", f[0]);
        assert_eq!(samples.to_string(), f[3], "{}", f[0]);
        assert_eq!(format!("{hash:016x}"), f[4], "{}", f[0]);
        // Apple's encoder through ffmpeg ends its stream with a frame claiming no samples, which
        // both decoders refuse.
        assert_eq!(refused, usize::from(f[0].starts_with("at-")), "{}", f[0]);
        checked += 1;
    }
    assert_eq!(checked, 13);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn crafted_frames_decode_as_the_decoders_decide() {
    let crafted = std::fs::read_to_string(folder().join("crafted.txt")).unwrap();
    let mut checked = 0;
    for line in crafted.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let config = Config::parse(&hex(f[1])).unwrap();
        let mut decoder = Decoder::new(config, Limits::default());
        let decoded = decoder.decode(&hex(f[2]));
        if f[3] == "refused" {
            assert!(
                matches!(decoded, Err(Error::Invalid { .. })),
                "{}: {decoded:?}",
                f[0]
            );
        } else {
            let mut hash = Hash::new();
            hash.block(&decoded.unwrap());
            assert_eq!(format!("{:016x}", hash.0), f[3], "{}", f[0]);
        }
        checked += 1;
    }
    assert_eq!(checked, 21);
}
