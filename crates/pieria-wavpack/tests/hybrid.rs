//! Decodes the hybrid test files `tests/files/hybrid.py` makes with WavPack's own encoder, and
//! checks them against `hybrid.txt`: without the correction file sample for sample as
//! `wvunpack -i` decodes them, and with it as the encoder's source.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::{Error, Limits, Source, Threads};
use pieria_wavpack::{
    Decoder, Frame, Header, Samples, each_frame_corrected, each_frame_threaded_corrected,
};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// What decoding gave, as `hybrid.py` records it: channels, the sample type, samples per
/// channel, and the FNV-1a 64 hash of the samples as 32-bit words.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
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

/// Decodes `wv` with `wvc`, if given, on `threads` threads.
fn decode(wv: &[u8], wvc: Option<&Vec<u8>>, threads: usize) -> Result<Summary, Error> {
    let mut summary = Summary::new();
    let correction = wvc.map(|c| c as &(dyn Source + Sync));
    let limits = Limits::default();
    let add = |frame: &Frame<'_>| {
        summary.add(frame);
        Ok(ControlFlow::Continue(()))
    };
    if threads == 1 {
        each_frame_corrected(wv, correction, &limits, add)?;
    } else {
        each_frame_threaded_corrected(wv, correction, &limits, Threads::new(threads), add)?;
    }
    Ok(summary)
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(folder().join(name)).unwrap()
}

#[test]
fn hybrid_files_match_wvunpack_without_the_correction_and_the_source_with_it() {
    let reference = std::fs::read_to_string(folder().join("hybrid.txt")).unwrap();
    let (mut lossy, mut lossless) = (0, 0);
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let wv = read(f[0]);
        let expected = |hash: &str| Summary {
            channels: f[1].parse().unwrap(),
            kind: f[2].to_owned(),
            samples: f[3].parse().unwrap(),
            hash: u64::from_str_radix(hash, 16).unwrap(),
        };
        for threads in [1, 3] {
            assert_eq!(
                decode(&wv, None, threads).unwrap(),
                expected(f[4]),
                "{}",
                f[0]
            );
        }
        lossy += 1;
        if f[5] != "-" {
            let wvc = read(&format!("{}c", f[0]));
            for threads in [1, 3] {
                let decoded = decode(&wv, Some(&wvc), threads).unwrap();
                assert_eq!(decoded, expected(f[5]), "{} with its correction", f[0]);
            }
            lossless += 1;
        }
    }
    assert_eq!((lossy, lossless), (19, 16));
}

/// The blocks of a WavPack file, as they lie in it.
fn blocks(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let size = Header::parse(&data[at..]).unwrap().size;
        out.push(&data[at..at + size]);
        at += size;
    }
    out
}

#[test]
fn blocks_past_the_end_of_a_cut_correction_file_decode_without_it() {
    // hybrid-stereo16.wv is 8 blocks; with only its correction file's first, the first frame
    // is the source's and the rest are as without the correction file.
    let wv = read("hybrid-stereo16.wv");
    let wvc = read("hybrid-stereo16.wvc");
    let first = blocks(&wvc)[0].to_vec();
    let frames = |wvc: Option<&Vec<u8>>| {
        let mut out = Vec::new();
        let correction = wvc.map(|c| c as &(dyn Source + Sync));
        each_frame_corrected(wv.as_slice(), correction, &Limits::default(), |frame| {
            let mut s = Summary::new();
            s.add(frame);
            out.push(s);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        out
    };
    let (cut, whole, none) = (frames(Some(&first)), frames(Some(&wvc)), frames(None));
    assert_eq!(cut.len(), 8);
    assert_eq!(cut[0], whole[0]);
    assert_ne!(cut[0], none[0]);
    assert_eq!(cut[1..], none[1..]);
}

#[test]
fn a_damaged_correction_block_is_refused_and_one_for_another_block_ignored() {
    let wv = read("hybrid-stereo16.wv");
    let wvc = read("hybrid-stereo16.wvc");
    let (main, correction) = (blocks(&wv), blocks(&wvc));
    let header = Header::parse(main[0]).unwrap();
    let mut damaged = correction[0].to_vec();
    let last = damaged.len() - 8;
    damaged[last] ^= 0x10;
    let damaged_header = Header::parse(&damaged).unwrap();
    let mut decoder = Decoder::new(Limits::default());
    let decoded = decoder.block_corrected(
        &header,
        &main[0][32..],
        Some((damaged_header, &damaged[32..])),
    );
    assert!(matches!(decoded, Err(Error::Invalid { .. })), "{decoded:?}");
    // The second block's correction block, given with the first: no match, so lossy.
    let other = Header::parse(correction[1]).unwrap();
    let mut s = Summary::new();
    let frame =
        decoder.block_corrected(&header, &main[0][32..], Some((other, &correction[1][32..])));
    s.add(&frame.unwrap().unwrap());
    let mut lossy = Summary::new();
    lossy.add(&decoder.block(&header, &main[0][32..]).unwrap().unwrap());
    assert_eq!(s, lossy);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn crafted_hybrid_blocks_decode_as_wvunpack_decodes_them_or_are_refused() {
    let crafted = std::fs::read_to_string(folder().join("hybrid-crafted.txt")).unwrap();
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
                    Err(Error::Unsupported { .. } | Error::Invalid { .. })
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
    assert_eq!(checked, 18);
}

/// A source that counts the bytes read from it.
struct Counting {
    data: Vec<u8>,
    read: std::sync::atomic::AtomicU64,
}

impl Source for Counting {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read_at(offset, buf)?;
        self.read
            .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

#[test]
fn a_correction_file_without_blocks_is_searched_once() {
    // 8 blocks, and 1 MiB of zeros as their correction file: searched through once, not once
    // a block.
    let wv = read("hybrid-stereo16.wv");
    let zeros = Counting {
        data: vec![0; 1 << 20],
        read: std::sync::atomic::AtomicU64::new(0),
    };
    for threads in [1, 3] {
        zeros.read.store(0, std::sync::atomic::Ordering::Relaxed);
        let correction = Some(&zeros as &(dyn Source + Sync));
        let limits = Limits::default();
        let count = |_: &Frame<'_>| Ok(ControlFlow::Continue(()));
        let frames = if threads == 1 {
            each_frame_corrected(wv.as_slice(), correction, &limits, count)
        } else {
            each_frame_threaded_corrected(
                wv.as_slice(),
                correction,
                &limits,
                Threads::new(threads),
                count,
            )
        };
        assert_eq!(frames.unwrap(), 8);
        let read = zeros.read.load(std::sync::atomic::Ordering::Relaxed);
        assert!(read <= 2 << 20, "{read} bytes read on {threads} threads");
    }
}

#[test]
fn edge_files_match_wvunpack_without_the_correction_and_the_source_with_it() {
    // hybrid-edges.py's files, in hybrid.txt's format: correction files of blocks with the
    // cross-channel terms -1 and -2 and of `--optimize-int32`, and lossy 32-bit integers with
    // ones shifted in.
    let reference = std::fs::read_to_string(folder().join("hybrid-edges.txt")).unwrap();
    let (mut lossy, mut lossless) = (0, 0);
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let wv = read(f[0]);
        let expected = |hash: &str| Summary {
            channels: f[1].parse().unwrap(),
            kind: f[2].to_owned(),
            samples: f[3].parse().unwrap(),
            hash: u64::from_str_radix(hash, 16).unwrap(),
        };
        let wvc = (f[5] != "-").then(|| read(&format!("{}c", f[0])));
        for threads in [1, 3] {
            let decoded = decode(&wv, None, threads).unwrap();
            assert_eq!(decoded, expected(f[4]), "{}", f[0]);
            if let Some(wvc) = &wvc {
                let decoded = decode(&wv, Some(wvc), threads);
                let decoded = decoded.map_err(|e| format!("{}: {e:?}", f[0])).unwrap();
                assert_eq!(decoded, expected(f[5]), "{} with its correction", f[0]);
            }
        }
        lossy += 1;
        lossless += usize::from(wvc.is_some());
    }
    assert_eq!((lossy, lossless), (8, 6));
}
