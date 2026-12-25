//! Decodes audio from AVI files made here around the raw streams `tests/files/make.sh` made: cut
//! into chunks every way AVI files come, with the times their headers give.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_audio::{Audio, Timed, each_block, each_block_from, each_block_timed};
use pieria_core::Limits;
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};

#[path = "avi/file.rs"]
mod file;

use file::{Header, avi, extensible};

fn read(name: &str) -> Vec<u8> {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    std::fs::read(files.join(name)).unwrap()
}

/// A block's samples, one channel after the other, as bits.
fn bits(audio: &Audio<'_>) -> Vec<u32> {
    match audio {
        Audio::Int(b) => b.samples.iter().map(|&s| s as u32).collect(),
        Audio::Float(b) => b.samples.iter().map(|s| s.to_bits()).collect(),
    }
}

/// Every block's samples, and the speakers.
fn decode(data: &[u8]) -> (Vec<Vec<u32>>, Vec<u32>) {
    let (mut out, mut order) = (Vec::new(), Vec::new());
    each_block(data, None, &Limits::default(), |audio, speakers| {
        order = speakers.to_vec();
        out.push(bits(audio));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (out, order)
}

/// Every block from `from_ns` on: where it sits on the file's timeline, and its samples.
fn placed(data: &[u8], from_ns: u64) -> Vec<(i64, Vec<u32>)> {
    let mut out = Vec::new();
    let limits = Limits::default();
    let each = |audio: &Audio<'_>, _: &[u32], at| {
        out.push((at, bits(audio)));
        Ok(ControlFlow::Continue(()))
    };
    each_block_from(data, None, &limits, from_ns, |_| {}, each).unwrap();
    out
}

/// Each block's place by its time in the file.
fn timed(data: &[u8]) -> Vec<Timed> {
    let mut out = Vec::new();
    each_block_timed(data, None, &Limits::default(), None, |_, _, timed| {
        out.push(timed.unwrap());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// A stream of `tag` at 32 kHz counted in bytes, `per_second` of them.
fn in_bytes(tag: u16, per_second: u32) -> Header<'static> {
    Header {
        tag,
        channels: 2,
        rate: 32_000,
        block: 1,
        bits: 0,
        extra: &[],
        tick: (1, per_second),
        start: 0,
        size: 1,
    }
}

/// 16-bit mono PCM at 8 kHz.
const MONO: Header<'static> = Header {
    tag: 1,
    channels: 1,
    rate: 8000,
    block: 2,
    bits: 16,
    extra: &[],
    tick: (1, 8000),
    start: 0,
    size: 2,
};

/// The ADTS frames of `data`.
fn adts(data: &[u8]) -> Vec<&[u8]> {
    let (mut frames, mut rest) = (Vec::new(), data);
    while rest.len() > 7 {
        let size =
            usize::from(rest[3] & 3) << 11 | usize::from(rest[4]) << 3 | usize::from(rest[5] >> 5);
        let (frame, after) = rest.split_at(size);
        frames.push(frame);
        rest = after;
    }
    frames
}

#[test]
fn frames_cut_into_chunks_anywhere_decode_as_the_raw_stream() {
    for (name, tag) in [
        ("mp2.mp2", 0x50),
        ("ac3.ac3", 0x2000),
        ("dts.dts", 0x2001),
        ("aac.aac", 0xFF),
        ("aac.aac", 0x1600),
    ] {
        let raw = read(name);
        let whole = decode(&raw);
        for chunk in [700, 1000, 4096, raw.len()] {
            let chunks: Vec<&[u8]> = raw.chunks(chunk).collect();
            let file = avi(&in_bytes(tag, 24_000), &chunks);
            assert!(decode(&file) == whole, "{name} by {chunk}");
        }
    }
}

#[test]
fn mp3_keeps_every_frame_as_ffmpeg_does() {
    // After its tag: the frame that says how many follow, then those.
    let raw = read("mp3.mp3");
    let raw = &raw[44..];
    let whole = decode(&avi(&in_bytes(0x55, 8000), &[raw])).0;
    assert_eq!(whole[0].len(), 2 * 1152);
    for chunk in [100, 1000] {
        let chunks: Vec<&[u8]> = raw.chunks(chunk).collect();
        assert!(decode(&avi(&in_bytes(0x55, 8000), &chunks)).0 == whole);
    }
    // The same samples as the raw file's, which drops the encoder's delay.
    let left = |blocks: &[Vec<u32>]| -> Vec<u32> {
        blocks
            .iter()
            .flat_map(|b| b[..b.len() / 2].to_vec())
            .collect()
    };
    let (all, trimmed) = (left(&whole), left(&decode(&read("mp3.mp3")).0));
    assert!(all.windows(trimmed.len()).any(|w| w == trimmed));
}

#[test]
fn aac_comes_raw_beside_its_setup_or_with_headers_whatever_the_setup() {
    let raw = read("aac.aac");
    let frames = adts(&raw);
    // LC at 32 kHz, 5.1.
    let setup = [0x12, 0xB0];
    let bare: Vec<&[u8]> = frames.iter().map(|f| &f[7..]).collect();
    let header = Header {
        extra: &setup,
        tick: (1024, 32_000),
        size: 0,
        ..in_bytes(0xFF, 0)
    };
    let whole = decode(&raw).0;
    for (chunks, how) in [(&bare, "raw"), (&frames, "ADTS")] {
        assert!(decode(&avi(&header, chunks)).0 == whole, "{how}");
    }
}

#[test]
fn pcm_of_every_size_decodes_to_its_samples() {
    let floats: Vec<u8> = [0.5f32, -0.25]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    for (tag, bits, data, samples) in [
        (1, 8, vec![0x80, 0x90], [0, 16u32]),
        (1, 16, vec![1, 2, 0xFE, 0xFF], [0x201, -2i32 as u32]),
        (
            1,
            24,
            vec![1, 2, 3, 0xFE, 0xFF, 0xFF],
            [0x3_0201, -2i32 as u32],
        ),
        (3, 32, floats, [0.5f32.to_bits(), (-0.25f32).to_bits()]),
    ] {
        for wide in [false, true] {
            let extra = extensible(tag, bits, 4);
            let header = Header {
                tag: if wide { 0xFFFE } else { tag },
                extra: if wide { &extra } else { &[] },
                block: bits / 8,
                bits,
                size: u32::from(bits / 8),
                ..MONO
            };
            let (blocks, speakers) = decode(&avi(&header, &[&data]));
            assert_eq!(blocks.concat(), samples, "{bits} bits, tag {tag}");
            assert_eq!(speakers, [C]);
        }
    }
}

#[test]
fn a_channel_mask_names_the_speakers() {
    let extra = extensible(1, 16, 0x3F);
    let header = Header {
        tag: 0xFFFE,
        channels: 6,
        block: 12,
        size: 12,
        extra: &extra,
        ..MONO
    };
    let file = avi(&header, &[&[0; 24]]);
    assert_eq!(decode(&file).1, [L, R, C, LFE1, LS, RS]);
}

#[test]
fn a_chunks_last_bytes_without_a_whole_sample_are_dropped_as_ffmpeg_drops_them() {
    let file = avi(&MONO, &[&[1, 0, 2, 0, 9], &[3, 0]]);
    assert_eq!(decode(&file).0.concat(), [1, 2, 3]);
    // And the times go by the samples.
    let at: Vec<f64> = timed(&file).iter().map(|t| t.at).collect();
    assert_eq!(at, [0.0, 2.0]);
}

#[test]
fn a_streams_start_moves_every_block_on_the_files_timeline_alone() {
    let samples = [0u8; 1600];
    let chunks: Vec<&[u8]> = samples.chunks(400).collect();
    let file = avi(
        &Header {
            start: 4000,
            ..MONO
        },
        &chunks,
    );
    let at: Vec<i64> = placed(&file, 0).iter().map(|b| b.0).collect();
    assert_eq!(at, [4000, 4200, 4400, 4600]);
    // Times count from the stream's own first sample.
    assert_eq!(timed(&file)[1].at, 200.0);

    // Bytes at 8,000 a second: 0.25 s, 8,000 samples.
    let start = Header {
        start: 2000,
        ..in_bytes(0x2000, 8000)
    };
    assert_eq!(placed(&avi(&start, &[&read("ac3.ac3")]), 0)[0].0, 8000);
}

#[test]
fn a_header_with_the_wrong_byte_rate_moves_nothing() {
    // The stream has 16,000 bytes a second or so, whatever is said here.
    let raw = read("ac3.ac3");
    let chunks: Vec<&[u8]> = raw.chunks(500).collect();
    for per_second in [4000, 40_000] {
        let file = avi(&in_bytes(0x2000, per_second), &chunks);
        for (n, timed) in timed(&file).iter().enumerate() {
            assert_eq!(timed.at, 1536.0 * n as f64);
        }
    }
}

#[test]
fn frames_that_dont_decode_leave_the_later_ones_in_their_place() {
    let raw = read("ac3.ac3");
    let size = raw.len() / 11;
    let mut hurt = raw.clone();
    // The third frame, its sync word gone too, and the seventh.
    hurt[2 * size..3 * size].fill(0x55);
    hurt[6 * size + 20..7 * size].fill(0x55);
    let whole = placed(&avi(&in_bytes(0x2000, 24_000), &[&raw]), 0);
    let a_frame_each = Header {
        tick: (1536, 32_000),
        size: 0,
        ..in_bytes(0x2000, 0)
    };
    for (header, chunk) in [(in_bytes(0x2000, 24_000), 1000), (a_frame_each, size)] {
        let chunks: Vec<&[u8]> = hurt.chunks(chunk).collect();
        let file = avi(&header, &chunks);
        let blocks = placed(&file, 0);
        let at: Vec<i64> = blocks.iter().map(|b| b.0 / 1536).collect();
        assert_eq!(at, [0, 1, 3, 4, 5, 7, 8, 9, 10], "by {chunk}");
        // Past the frame after a gap, whose overlap is the lost one's.
        assert!(blocks[4] == whole[5] && blocks[8] == whole[10]);
        let times: Vec<f64> = timed(&file).iter().map(|t| t.at / 1536.0).collect();
        assert_eq!(times, [0.0, 1.0, 3.0, 4.0, 5.0, 7.0, 8.0, 9.0, 10.0]);
    }
}

#[test]
fn a_window_reads_from_near_its_start_where_the_chunks_say_where_they_are() {
    let samples: Vec<u8> = (0..32_000i16).flat_map(i16::to_le_bytes).collect();
    let chunks: Vec<&[u8]> = samples.chunks(1000).collect();
    let header = Header { start: 800, ..MONO };
    let blocks = placed(&avi(&header, &chunks), 3_000_000_000);
    // A second before: sample 15,200 of the stream, in the chunk from 15,000.
    assert_eq!(blocks[0].0, 15_800);
    assert!(blocks.iter().all(|(at, s)| i64::from(s[0]) + 800 == *at));
    assert_eq!(blocks.last().unwrap().0, 32_300);

    // DTS a frame a chunk, 512 samples at 8 kHz.
    let raw = read("dts.dts");
    let chunks: Vec<&[u8]> = raw.chunks(raw.len() / 32).collect();
    let header = Header {
        rate: 8000,
        tick: (512, 8000),
        size: 0,
        ..in_bytes(0x2001, 0)
    };
    let file = avi(&header, &chunks);
    let (full, later) = (placed(&file, 0), placed(&file, 1_500_000_000));
    // Half a second in: 4,000 samples, in frame 7.
    assert_eq!((full.len(), later[0].0), (32, 7 * 512));
    assert!(later[1..] == full[8..]);
}

#[test]
fn pcm_in_other_blocks_than_its_samples_is_refused() {
    let header = Header { block: 4, ..MONO };
    let limits = Limits::default();
    let each = |_: &Audio<'_>, _: &[u32]| Ok(ControlFlow::Continue(()));
    let refused = each_block(avi(&header, &[&[0; 8]]).as_slice(), None, &limits, each);
    assert!(refused.is_err());
}
