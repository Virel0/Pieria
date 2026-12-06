//! Decodes the test files `tests/files/make.sh` makes, and the blocks `tests/files/crafted.py`
//! crafts, and checks them against ffmpeg's decode (`reference.txt` and `crafted.txt`), sample
//! for sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::{Error, Limits, Threads};
use pieria_wavpack::{
    Decoder, Frame, Header, Samples, each_frame, each_frame_threaded, matroska_blocks,
};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// What decoding gave, as `reference.py` records it: channels, the sample type, samples per
/// channel, and the FNV-1a 64 hash of the samples as ffmpeg writes them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Summary {
    channels: u8,
    kind: String,
    samples: usize,
    hash: u64,
}

impl Summary {
    fn new() -> Self {
        Self {
            hash: 0xCBF2_9CE4_8422_2325,
            ..Self::default()
        }
    }

    fn add(&mut self, frame: &Frame<'_>) {
        let (channels, len, kind) = match frame.samples {
            Samples::Int(b) => (b.channels, b.len, b.bits_per_sample.to_string()),
            Samples::Float(b) => (b.channels, b.len, "float".to_owned()),
        };
        (self.channels, self.kind) = (channels, kind);
        self.samples += len;
        for i in 0..len {
            for c in 0..usize::from(channels) {
                let bytes = match frame.samples {
                    Samples::Int(b) => (b.samples[c * len + i]
                        << (32 - u32::from(b.bits_per_sample)))
                    .to_le_bytes(),
                    Samples::Float(b) => b.samples[c * len + i].to_le_bytes(),
                };
                for byte in bytes {
                    self.hash = (self.hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
                }
            }
        }
    }
}

fn decode(name: &str) -> Summary {
    let path = folder().join(name);
    let file = std::fs::File::open(&path).unwrap();
    let limits = Limits::default();
    let mut summary = Summary::new();
    if name.ends_with(".mka") {
        let mkv = pieria_mkv::read(&file, &limits).unwrap();
        let track = &mkv.tracks[0];
        assert_eq!(track.codec_id, "A_WAVPACK4");
        let version = u16::from_le_bytes([track.codec_private[0], track.codec_private[1]]);
        let mut decoder = Decoder::new(limits);
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
            for block in matroska_blocks(&f.data, version) {
                let (header, body) = block.unwrap();
                if let Some(frame) = decoder.block(&header, body).unwrap() {
                    summary.add(&frame);
                }
            }
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    } else {
        each_frame(&file, &limits, |frame| {
            summary.add(frame);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    }
    summary
}

#[test]
fn files_match_ffmpegs_decode_and_their_sources() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let summary = decode(f[0]);
        let expected = Summary {
            channels: f[1].parse().unwrap(),
            kind: f[2].to_owned(),
            samples: f[3].parse().unwrap(),
            hash: u64::from_str_radix(f[4], 16).unwrap(),
        };
        assert_eq!(summary, expected, "{}", f[0]);
        checked += 1;
    }
    assert_eq!(checked, 16);
}

#[test]
fn frames_decoded_on_threads_are_the_same_frames() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    for name in reference.lines().filter_map(|l| l.split(' ').next()) {
        if name.ends_with(".mka") {
            continue;
        }
        let file = std::fs::File::open(folder().join(name)).unwrap();
        let mut threaded = Summary::new();
        let frames = each_frame_threaded(&file, &Limits::default(), Threads::new(3), |frame| {
            threaded.add(frame);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert!(frames > 0);
        assert_eq!(threaded, decode(name), "{name}");
    }
}

#[test]
fn threads_fail_a_frame_the_file_never_finishes_as_one_thread_does() {
    // mono8.wv's first block alone, in hybrid mode and not its frame's last.
    let data = std::fs::read(folder().join("mono8.wv")).unwrap();
    let size = Header::parse(&data).unwrap().size;
    let mut block = data[..size].to_vec();
    let flags = u32::from_le_bytes(block[24..28].try_into().unwrap());
    block[24..28].copy_from_slice(&((flags | 1 << 3) & !(1 << 12)).to_le_bytes());
    let limits = Limits::default();
    let one = each_frame(block.as_slice(), &limits, |_| Ok(ControlFlow::Continue(())));
    let two = each_frame_threaded(block.as_slice(), &limits, Threads::new(2), |_| {
        Ok(ControlFlow::Continue(()))
    });
    assert!(matches!(one, Err(Error::Unsupported { .. })));
    assert_eq!(one, two);
}

#[test]
fn threads_hand_on_the_frames_before_an_error_in_the_file() {
    // mono8.wv's first block, then a block of a version Pieria doesn't take.
    let data = std::fs::read(folder().join("mono8.wv")).unwrap();
    let size = Header::parse(&data).unwrap().size;
    let mut file = data[..size].to_vec();
    let mut other = data[..size].to_vec();
    other[8] = 0x01;
    file.extend(other);
    let limits = Limits::default();
    let mut lengths = [Vec::new(), Vec::new()];
    for (threads, lengths) in [1, 2].into_iter().zip(lengths.iter_mut()) {
        let decoded = each_frame_threaded(file.as_slice(), &limits, Threads::new(threads), |f| {
            lengths.push(match f.samples {
                Samples::Int(b) => b.len,
                Samples::Float(b) => b.len,
            });
            Ok(ControlFlow::Continue(()))
        });
        assert!(matches!(decoded, Err(Error::Unsupported { .. })));
    }
    assert_eq!(lengths[0], [512]);
    assert_eq!(lengths[0], lengths[1]);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn crafted_blocks_decode_as_ffmpeg_decodes_them_or_are_refused() {
    let crafted = std::fs::read_to_string(folder().join("crafted.txt")).unwrap();
    let mut checked = 0;
    for line in crafted.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let data = hex(f[1]);
        let header = Header::parse(&data).unwrap();
        let mut decoder = Decoder::new(Limits::default());
        let decoded = decoder.block(&header, &data[32..header.size]);
        if f[2] == "refused" {
            assert!(
                matches!(
                    decoded,
                    Err(Error::Invalid { .. } | Error::Unsupported { .. })
                ),
                "{}: {decoded:?}",
                f[0]
            );
        } else {
            let mut summary = Summary::new();
            let frame = decoded.map_err(|e| format!("{}: {e:?}", f[0])).unwrap();
            summary.add(&frame.unwrap());
            assert_eq!(format!("{:016x}", summary.hash), f[2], "{}", f[0]);
        }
        checked += 1;
    }
    assert_eq!(checked, 64);
}

#[test]
fn threads_go_on_past_a_damaged_block_to_one_that_ends_the_file() {
    // mono8.wv's first block twice, neither first nor last of a frame: the first fails as
    // damage, the second, in hybrid mode, ends decoding, on threads as on one.
    let data = std::fs::read(folder().join("mono8.wv")).unwrap();
    let size = Header::parse(&data).unwrap().size;
    let mut file = Vec::new();
    for extra in [0, 1 << 3] {
        let mut block = data[..size].to_vec();
        let flags = u32::from_le_bytes(block[24..28].try_into().unwrap());
        let flags = (flags | extra) & !(1 << 11 | 1 << 12);
        block[24..28].copy_from_slice(&flags.to_le_bytes());
        file.extend(block);
    }
    let limits = Limits::default();
    for threads in [1, 2] {
        let decoded = each_frame_threaded(file.as_slice(), &limits, Threads::new(threads), |_| {
            Ok(ControlFlow::Continue(()))
        });
        assert!(
            matches!(decoded, Err(Error::Unsupported { .. })),
            "{threads}"
        );
    }
}
