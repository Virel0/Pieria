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

use pieria_core::{Error, Limits};
use pieria_wavpack::{Decoder, Frame, Header, Samples, each_frame, matroska_blocks};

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
