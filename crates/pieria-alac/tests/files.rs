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

use pieria_alac::{Block, Config, Decoder, Encoder, Frame, Settings};
use pieria_core::{Error, Limits, Threads};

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

/// A file's ALAC setup and frames.
fn frames(name: &str) -> (Config, Vec<Vec<u8>>) {
    let file = std::fs::File::open(folder().join(name)).unwrap();
    let limits = Limits::default();
    let mut frames = Vec::new();
    if name.ends_with(".mka") {
        let mkv = pieria_mkv::read(&file, &limits).unwrap();
        let track = &mkv.tracks[0];
        assert_eq!(track.codec_id, "A_ALAC");
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
            frames.push(f.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (Config::parse(&track.codec_private).unwrap(), frames)
    } else {
        let movie = pieria_mp4::read(&file, &limits).unwrap();
        let track = &movie.tracks[0];
        let config = Config::from_atom(track.entries[0].atom(b"alac").unwrap()).unwrap();
        pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
            frames.push(s.data);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        (config, frames)
    }
}

/// What decoding a file's ALAC track gave: channels, bit depth, samples per channel, the hash,
/// and how many frames were refused.
fn decode(name: &str) -> (u8, u8, usize, u64, usize) {
    let (config, frames) = frames(name);
    let mut decoder = Decoder::new(config, Limits::default());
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
    assert_eq!(checked, 30);
}

/// Every channel of every frame of a file that decodes, one channel's samples after another's.
fn planar(config: Config, frames: &[Vec<u8>]) -> Vec<Vec<i32>> {
    let mut decoder = Decoder::new(config, Limits::default());
    let mut channels = vec![Vec::new(); usize::from(config.channels)];
    for frame in frames {
        if let Ok(block) = decoder.decode(frame) {
            for (c, to) in channels.iter_mut().enumerate() {
                to.extend_from_slice(block.channel(c).unwrap());
            }
        }
    }
    channels
}

#[test]
fn every_file_encodes_back_to_its_samples_in_fewer_bytes() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    for line in reference.lines() {
        let name = line.split(' ').next().unwrap();
        let (config, frames) = frames(name);
        let source = planar(config, &frames);
        let settings = Settings {
            frame_length: config.frame_length,
            ..Settings::new(config.sample_rate, config.channels, config.bit_depth)
        };
        let len = source[0].len();
        let all: Vec<i32> = source.concat();
        let block = Block {
            sample_rate: config.sample_rate,
            bits_per_sample: config.bit_depth,
            channels: config.channels,
            len,
            samples: &all,
        };
        let mut encoder =
            Encoder::with_threads(settings, Threads::new(2), &Limits::default()).unwrap();
        let mut ours = Vec::new();
        let mut keep = |f: Frame<'_>| {
            ours.push(f.data.to_vec());
            Ok(())
        };
        encoder.push(&block, &mut keep).unwrap();
        let cookie = encoder.finish(&mut keep).unwrap().cookie();
        let back = planar(Config::parse(&cookie).unwrap(), &ours);
        assert_eq!(back, source, "{name}");
        let size = |f: &[Vec<u8>]| f.iter().map(Vec::len).sum::<usize>();
        assert!(size(&ours) <= size(&frames), "{name}");
    }
}
