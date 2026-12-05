//! Decoding on several threads gives what decoding on one gives: the same blocks in the same
//! order, the same count of bytes skipped and MD5 check, and the same error at the same place,
//! on every test file, on damaged copies of them, and on long files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};
use pieria_flac::{
    Decoded, Encoder, STREAMINFO_AT, Settings, each_block, each_block_threaded, file_header, read,
    stream_info_block,
};

/// A block as the callback saw it.
type Seen = (u32, u8, u8, Vec<i32>);

/// Every block of the FLAC file `data`, up to `stop` of them, and how decoding ended, on
/// `threads` threads (one through `each_block` itself).
fn decode(
    data: &[u8],
    limits: &Limits,
    threads: usize,
    stop: usize,
) -> (Vec<Seen>, Result<Decoded, Error>) {
    let file = read(data, limits).unwrap();
    let mut seen = Vec::new();
    let mut each = |block: &Block| {
        seen.push((
            block.sample_rate,
            block.bits_per_sample,
            block.channels,
            block.samples.to_vec(),
        ));
        Ok(if seen.len() < stop {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let result = if threads == 1 {
        each_block(data, &file, limits, true, &mut each)
    } else {
        each_block_threaded(data, &file, limits, Threads::new(threads), true, &mut each)
    };
    (seen, result)
}

/// Checks that each of `counts` threads decodes `data` as one does.
fn same_on(counts: &[usize], data: &[u8], limits: &Limits, stop: usize, what: &str) {
    let one = decode(data, limits, 1, stop);
    for &threads in counts {
        let many = decode(data, limits, threads, stop);
        assert_eq!(one.1, many.1, "{what}, {threads} threads");
        assert_eq!(one.0.len(), many.0.len(), "{what}, {threads} threads");
        assert!(one.0 == many.0, "{what}, {threads} threads: blocks differ");
    }
}

fn test_files() -> Vec<(String, Vec<u8>)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".flac"))
        .map(|n| {
            let data = std::fs::read(folder.join(&n)).unwrap();
            (n, data)
        })
        .collect();
    files.sort();
    assert!(files.len() >= 47);
    files
}

#[test]
fn every_test_file_decodes_the_same_on_several_threads() {
    for (name, data) in test_files() {
        same_on(&[2, 3, 8], &data, &Limits::default(), usize::MAX, &name);
        // Stopped by the caller partway.
        same_on(&[3], &data, &Limits::default(), 3, &name);
    }
}

/// Damaged copies of `data`, whose audio starts at `audio`: bytes changed, junk put between
/// frames, the end cut off or added to, a stretch dropped or repeated.
fn damaged(data: &[u8], audio: usize) -> Vec<(String, Vec<u8>)> {
    let mut copies = Vec::new();
    let len = data.len();
    let span = len - audio;
    for i in 1..12 {
        let at = audio + span * i / 12;
        for flip in [0x01u8, 0x80, 0xFF] {
            let mut d = data.to_vec();
            d[at] ^= flip;
            copies.push((format!("byte {at} ^ {flip:#x}"), d));
        }
        let mut d = data.to_vec();
        d.splice(
            at..at,
            [0xFF, 0xF8, 0x69, 0x18, 0x00, 0x00, 0xBF, 0x03, 0x58],
        );
        copies.push((format!("a false header at {at}"), d));
        let mut d = data.to_vec();
        d.splice(at..at, (0..700u32).map(|n| (n * 37 % 251) as u8));
        copies.push((format!("junk at {at}"), d));
        copies.push((format!("cut at {at}"), data[..at].to_vec()));
        let mut d = data.to_vec();
        d.drain(at..(at + 100).min(len));
        copies.push((format!("100 bytes gone at {at}"), d));
        let mut d = data.to_vec();
        let again = data[at..(at + 5000).min(len)].to_vec();
        d.splice(at..at, again);
        copies.push((format!("5000 bytes again at {at}"), d));
    }
    let mut tagged = data.to_vec();
    tagged.extend(b"TAG".iter().copied().chain([0; 125]));
    copies.push(("an ID3v1 tag after".into(), tagged));
    copies
}

#[test]
fn damaged_files_decode_the_same_on_several_threads() {
    for (name, data) in test_files() {
        if ![
            "level-8.flac",
            "channels-6.flac",
            "bits-24.flac",
            "block-65535.flac",
        ]
        .contains(&name.as_str())
        {
            continue;
        }
        let audio = read(&data[..], &Limits::default()).unwrap().audio_at as usize;
        for (what, copy) in damaged(&data, audio) {
            same_on(
                &[3],
                &copy,
                &Limits::default(),
                usize::MAX,
                &format!("{name}, {what}"),
            );
        }
    }
}

#[test]
fn limits_too_tight_for_the_window_fail_the_same_on_several_threads() {
    let (_, data) = test_files()
        .into_iter()
        .find(|(n, _)| n == "level-8.flac")
        .unwrap();
    for max_allocation in [1000, 300_000, 2_000_000] {
        let limits = Limits {
            max_allocation,
            ..Limits::default()
        };
        same_on(
            &[2, 3, 8],
            &data,
            &limits,
            usize::MAX,
            &format!("{max_allocation} bytes"),
        );
    }
}

/// A FLAC file of `seconds` of two tones and a ramp, in frames of `block_size` samples.
fn long_file(seconds: usize, channels: u8, bits: u8, block_size: u16) -> Vec<u8> {
    let rate = 48_000;
    let mut settings = Settings::new(rate, channels, bits);
    settings.block_size = block_size;
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut out = file_header(&encoder.stream_info(), &[], 0).unwrap();
    let mut keep = |f: pieria_flac::Frame<'_>| {
        out.extend_from_slice(f.data);
        Ok(())
    };
    let len = 4800;
    let top = f64::from(1u32 << (bits - 2));
    let mut samples = vec![0i32; len * usize::from(channels)];
    for second in 0..seconds * 10 {
        for (i, s) in samples.iter_mut().enumerate() {
            let (c, n) = (i / len, (second * len + i % len) as f64);
            let tone = (n * (0.01 + 0.003 * c as f64)).sin() + 0.5 * (n * 0.071).sin();
            let noise = (n as i64 * 7919 % 97) as i32 % (1 << (bits - 4));
            *s = (tone * top * 0.6) as i32 + noise;
        }
        let block = Block {
            sample_rate: rate,
            bits_per_sample: bits,
            channels,
            len,
            samples: &samples,
        };
        encoder.push(&block, &mut keep).unwrap();
    }
    let info = encoder.finish(&mut keep).unwrap();
    let at = STREAMINFO_AT as usize;
    out[at..at + 34].copy_from_slice(&stream_info_block(&info));
    out
}

#[test]
fn long_files_decode_the_same_on_several_threads() {
    for (seconds, channels, bits, block_size) in
        [(20, 2, 16, 4096), (6, 6, 24, 1152), (1, 1, 8, 16)]
    {
        let data = long_file(seconds, channels, bits, block_size);
        let what = format!("{seconds} s, {channels} channels, {block_size} samples a frame");
        let (blocks, result) = decode(&data, &Limits::default(), 1, usize::MAX);
        assert_eq!(
            result.unwrap().md5,
            pieria_flac::Md5Check::Matches,
            "{what}"
        );
        assert!(blocks.len() > 200, "{what}");
        same_on(&[2, 3, 8], &data, &Limits::default(), usize::MAX, &what);
        same_on(&[3], &data, &Limits::default(), blocks.len() / 2, &what);
    }
}
