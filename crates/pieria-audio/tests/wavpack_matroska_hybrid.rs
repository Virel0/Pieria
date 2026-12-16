//! A hybrid WavPack track in Matroska decodes with the correction blocks its blocks carry, and
//! lossy without them. No Matroska file with them was at hand from any other tool, so the files
//! are made here as the Matroska codec mappings lay out `A_WAVPACK4` (its "WavPack" section):
//! each frame's blocks with their headers cut down in the Block, and the correction file's blocks
//! for the same frame, each its checksum, its size where the frame has more than one block, and
//! its sub-blocks, in a BlockAdditional with BlockAddID 1. The `.wv` and `.wvc` pairs are
//! `pieria-wavpack`'s, made by WavPack's own encoder, and `hybrid.txt` holds the hashes of their
//! lossy decode and of the encoder's source, which the lossless decode gives.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};
use pieria_mkv::{BlockAddition, BlockMore, Contents, Lace, Track, TrackKind, Writer};
use pieria_wavpack::{HEADER, Header, Samples};

/// The INITIAL and FINAL flags: a frame's first and last block.
const BOTH: u32 = (1 << 11) | (1 << 12);

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pieria-wavpack/tests/files")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(folder().join(name)).unwrap()
}

/// The blocks of a WavPack file that hold audio, header and sub-blocks, up to any tags after
/// them.
fn blocks(data: &[u8]) -> Vec<(Header, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Ok(header) = Header::parse(&data[at..]) {
        if header.samples > 0 {
            out.push((header, &data[at + HEADER..at + header.size]));
        }
        at += header.size;
    }
    out
}

/// One block's header as the codec mapping keeps it: flags and checksum in the Block, the
/// checksum alone in the BlockAdditional; then its size where the frame has more than one
/// block.
fn put(out: &mut Vec<u8>, header: &Header, body: &[u8], main: bool) {
    if main {
        out.extend(header.flags.to_le_bytes());
    }
    out.extend(header.crc.to_le_bytes());
    if header.flags & BOTH != BOTH {
        out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
    }
    out.extend(body);
}

/// A frame as a Matroska Block's data, and its BlockAdditional.
type Frame = (Vec<u8>, Vec<u8>);

/// Each frame of `wv`, as a Matroska Block's data, and the BlockAdditional of `wvc`'s blocks
/// for it.
fn frames(wv: &[u8], wvc: &[u8]) -> Vec<Frame> {
    let (main, correction) = (blocks(wv), blocks(wvc));
    assert_eq!(main.len(), correction.len());
    let mut out: Vec<Frame> = Vec::new();
    for ((m, body), (c, extra)) in main.iter().zip(&correction) {
        // The correction block's header is the main block's but for its size and checksum.
        assert_eq!(
            (c.block_index, c.samples, c.flags),
            (m.block_index, m.samples, m.flags)
        );
        if m.initial() {
            out.push((m.samples.to_le_bytes().to_vec(), Vec::new()));
        }
        let (data, addition) = out.last_mut().unwrap();
        put(data, m, body, true);
        put(addition, c, extra, false);
    }
    out
}

/// What decoding gives, as `hybrid.txt` records it: channels, the sample type, samples per
/// channel, and the FNV-1a 64 hash of the samples, interleaved, as 32-bit words.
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

    fn add(&mut self, audio: &Audio<'_>) {
        let (channels, len, kind) = match audio {
            Audio::Int(b) => (b.channels, b.len, b.bits_per_sample.to_string()),
            Audio::Float(b) => (b.channels, b.len, "float".to_owned()),
        };
        (self.channels, self.kind) = (channels, kind);
        self.samples += len;
        for i in 0..len {
            for c in 0..usize::from(channels) {
                let bytes = match audio {
                    Audio::Int(b) => (b.samples[c * len + i]
                        << (32 - u32::from(b.bits_per_sample)))
                    .to_le_bytes(),
                    Audio::Float(b) => b.samples[c * len + i].to_le_bytes(),
                };
                for byte in bytes {
                    self.hash = (self.hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
                }
            }
        }
    }
}

/// The track of a WavPack stream `wv`, with the codec mapping's BlockAdditionMapping for hybrid
/// WavPack (BlockAddIDType 1) where it carries `corrections`.
fn track(wv: &[u8], corrections: bool) -> (Track, u32) {
    let mut first = None;
    pieria_wavpack::each_frame(wv, &Limits::default(), |frame| {
        first = Some(match frame.samples {
            Samples::Int(b) => (b.sample_rate, b.channels, u64::from(b.bits_per_sample)),
            Samples::Float(b) => (b.sample_rate, b.channels, 32),
        });
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    let (rate, channels, bits) = first.unwrap();
    let mapping = BlockAddition {
        value: None,
        name: None,
        id_type: 1,
        extra_data: Vec::new(),
    };
    let track = Track {
        number: 1,
        uid: Some(1),
        kind: TrackKind::Audio,
        codec_id: "A_WAVPACK4".to_owned(),
        codec_private: blocks(wv)[0].0.version.to_le_bytes().to_vec(),
        name: None,
        language: "und".to_owned(),
        enabled: true,
        default: true,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        text_descriptions: None,
        original: None,
        commentary: None,
        default_duration_ns: None,
        codec_delay_ns: 0,
        seek_pre_roll_ns: 0,
        video: None,
        audio: Some(pieria_mkv::Audio {
            sampling_frequency: f64::from(rate),
            output_sampling_frequency: None,
            channels: u64::from(channels),
            bit_depth: Some(bits),
        }),
        compression: None,
        encrypted: false,
        chained_compression: false,
        max_block_addition_id: u64::from(corrections),
        block_additions: if corrections {
            vec![mapping]
        } else {
            Vec::new()
        },
    };
    (track, rate)
}

/// A Matroska file of the WavPack stream `wv`, its frames `frames` with their additions where
/// `corrections`, timed from the stream's rate.
fn matroska(wv: &[u8], frames: &[Frame], corrections: bool) -> Vec<u8> {
    let (track, rate) = track(wv, corrections);
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: std::slice::from_ref(&track),
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    let mut at = 0u64;
    for (data, addition) in frames {
        let additions = if corrections {
            vec![BlockMore {
                id: 1,
                data: addition.clone(),
            }]
        } else {
            Vec::new()
        };
        writer
            .frame(pieria_mkv::Frame {
                track: 1,
                timestamp: i64::try_from(at * 1000 / u64::from(rate)).unwrap(),
                keyframe: true,
                duration: None,
                lace: Lace { index: 0, count: 1 },
                discard_padding: None,
                additions,
                data: data.clone(),
            })
            .unwrap();
        at += u64::from(u32::from_le_bytes(data[..4].try_into().unwrap()));
    }
    writer.finish().unwrap().into_inner()
}

fn decode(file: &[u8]) -> Result<Summary, Error> {
    let mut summary = Summary::new();
    each_block(file, None, &Limits::default(), |audio, _| {
        summary.add(audio);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(summary)
}

#[test]
fn hybrid_matroska_tracks_decode_with_their_corrections_to_the_source() {
    let reference = std::fs::read_to_string(folder().join("hybrid.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        if f[5] == "-" {
            continue;
        }
        let expected = |hash: &str| Summary {
            channels: f[1].parse().unwrap(),
            kind: f[2].to_owned(),
            samples: f[3].parse().unwrap(),
            hash: u64::from_str_radix(hash, 16).unwrap(),
        };
        let (wv, wvc) = (read(f[0]), read(&format!("{}c", f[0])));
        let frames = frames(&wv, &wvc);
        let with = decode(&matroska(&wv, &frames, true)).unwrap();
        assert_eq!(with, expected(f[5]), "{} with its corrections", f[0]);
        let without = decode(&matroska(&wv, &frames, false)).unwrap();
        assert_eq!(without, expected(f[4]), "{} without", f[0]);
        checked += 1;
    }
    assert_eq!(checked, 16);
}

/// Every block of audio `pieria-audio` decodes from `file`, summed up one by one.
fn decode_each(file: &[u8]) -> Vec<Summary> {
    let mut out = Vec::new();
    each_block(file, None, &Limits::default(), |audio, _| {
        let mut s = Summary::new();
        s.add(audio);
        out.push(s);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// `name`'s frames, with its correction file's, and its lossless and lossy decodes, frame by
/// frame.
fn pair(name: &str) -> (Vec<u8>, Vec<Frame>, Vec<Summary>, Vec<Summary>) {
    let (wv, wvc) = (read(name), read(&format!("{name}c")));
    let frames = frames(&wv, &wvc);
    let lossless = decode_each(&matroska(&wv, &frames, true));
    let lossy = decode_each(&matroska(&wv, &frames, false));
    assert_eq!(lossless.len(), lossy.len());
    assert!(lossless.iter().zip(&lossy).all(|(a, b)| a != b));
    (wv, frames, lossless, lossy)
}

#[test]
fn a_cut_or_missing_correction_leaves_its_block_lossy() {
    let (wv, mut frames, lossless, lossy) = pair("hybrid-stereo16.wv");
    assert_eq!(lossless.len(), 8);
    // Cut short of its checksum, then empty.
    frames[1].1.truncate(2);
    frames[2].1.clear();
    let decoded = decode_each(&matroska(&wv, &frames, true));
    assert_eq!(decoded[..1], lossless[..1]);
    assert_eq!(decoded[1..3], lossy[1..3]);
    assert_eq!(decoded[3..], lossless[3..]);
}

#[test]
fn a_correction_block_whose_size_runs_past_the_end_leaves_the_rest_of_its_frame_lossy() {
    let (wv, mut frames, lossless, lossy) = pair("hybrid-surround.wv");
    // The first block's size, after its checksum, as large as it goes.
    frames[0].1[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let decoded = decode_each(&matroska(&wv, &frames, true));
    assert_eq!(decoded[0], lossy[0]);
    assert_eq!(decoded[1..], lossless[1..]);
}

#[test]
fn a_damaged_correction_fails_its_block_as_a_damaged_correction_file_does() {
    let (wv, mut frames, lossless, _) = pair("hybrid-stereo16.wv");
    let last = frames[4].1.len() - 8;
    frames[4].1[last] ^= 0x10;
    let decoded = decode_each(&matroska(&wv, &frames, true));
    assert_eq!(decoded.len(), 7);
    assert_eq!(decoded[..4], lossless[..4]);
    assert_eq!(decoded[4..], lossless[5..]);
}

#[test]
fn a_correction_on_a_lossless_track_is_passed_over() {
    let wv = read("clicks.wv");
    assert!(blocks(&wv).iter().all(|(h, _)| h.flags & (1 << 3) == 0));
    // Each block given a correction whose one sub-block runs far past its end.
    let mut frames = frames(&wv, &wv);
    for (_, addition) in &mut frames {
        *addition = [0, 0, 0, 0, 0x8B, 0xFF, 0xFF, 0xFF].to_vec();
    }
    let with = decode(&matroska(&wv, &frames, true)).unwrap();
    let without = decode(&matroska(&wv, &frames, false)).unwrap();
    assert_eq!(with, without);
    assert!(with.samples > 0);
}

#[test]
fn a_matroska_copy_keeps_the_corrections() {
    let (wv, frames, lossless, _) = pair("hybrid-stereo16.wv");
    let file = matroska(&wv, &frames, true);
    let limits = Limits::default();
    let mkv = pieria_mkv::read(file.as_slice(), &limits).unwrap();
    let copied = pieria_mkv::copy(file.as_slice(), &mkv, Cursor::new(Vec::new()), &limits)
        .unwrap()
        .into_inner();
    assert_eq!(decode_each(&copied), lossless);
}
