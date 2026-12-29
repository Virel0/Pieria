//! Decodes the test files `tests/files/make.sh` makes and checks them against the sources they
//! were made from (`reference.txt`), sample for sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_ape::{Info, Level, Samples, each_block, read};
use pieria_core::{Error, Limits, Threads};

fn load(name: &str) -> Vec<u8> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    std::fs::read(folder.join(name)).unwrap()
}

/// The names in `reference.txt`, each with the rest of its line.
fn reference() -> Vec<(String, String)> {
    let text = String::from_utf8(load("reference.txt")).unwrap();
    text.lines()
        .map(|l| l.split_once(' ').unwrap())
        .map(|(name, rest)| (name.to_owned(), rest.to_owned()))
        .collect()
}

/// A file's samples from `from` on, interleaved as ffmpeg writes them, with the channels and the
/// sample type as `reference.py` records them, or why it doesn't decode.
fn decode(data: &[u8], threads: usize, from: u64) -> Result<(String, Vec<u8>), Error> {
    let limits = Limits::default();
    let file = read(data, &limits)?;
    let (mut head, mut bytes) = (String::new(), Vec::new());
    let mut ints = Vec::new();
    let mut floats = Vec::new();
    each_block(data, &file, &limits, Threads::new(threads), from, |s| {
        match s {
            Samples::Int(b) => {
                head = format!("{} {}", b.channels, b.bits_per_sample);
                ints.clear();
                b.interleave(&mut ints);
                let shift = 32 - u32::from(b.bits_per_sample);
                bytes.extend(ints.iter().flat_map(|s| (s << shift).to_le_bytes()));
            }
            Samples::Float(b) => {
                head = format!("{} float", b.channels);
                floats.clear();
                b.interleave(&mut floats);
                bytes.extend(floats.iter().flat_map(|s: &f32| s.to_le_bytes()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((head, bytes))
}

/// `decode`'s result as `reference.py` records it.
fn summary(data: &[u8], threads: usize) -> String {
    let (head, bytes) = decode(data, threads, 0).unwrap();
    let channels: usize = head.split(' ').next().unwrap().parse().unwrap();
    let hash = bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
    });
    format!("{head} {} {hash:016x}", bytes.len() / 4 / channels)
}

#[test]
fn files_decode_to_their_sources_on_one_thread_and_on_three() {
    let reference = reference();
    assert_eq!(reference.len(), 55);
    for (name, expected) in reference {
        let data = load(&name);
        assert_eq!(summary(&data, 1), expected, "{name}");
        assert_eq!(summary(&data, 3), expected, "{name} on threads");
    }
}

#[test]
fn headers_say_what_files_hold() {
    let info = |name: &str| {
        read(load(name).as_slice(), &Limits::default())
            .unwrap()
            .info
    };
    let six = Info {
        version: 3990,
        level: Level::Normal,
        sample_rate: 48000,
        channels: 6,
        bits_per_sample: 8,
        float: false,
        frame_samples: 73_728,
        last_frame_samples: 960,
        frames: 1,
        mask: 0x3F,
    };
    assert_eq!(info("six8-2.ape"), six);
    assert_eq!(info("six8-2.ape").samples(), 960);
    // Plain WAV headers have no channel mask.
    assert_eq!(info("stereo16-5.ape").mask, 0);
    assert_eq!(info("stereo16-5.ape").level, Level::Insane);
    assert!(info("float-2.ape").float);
    let old = info("v394-frames.ape");
    assert_eq!((old.version, old.frames), (3940, 2));
    assert_eq!(old.samples(), 73_728 + 500);
    assert_eq!(info("wrapped.ape").samples(), 2205);
}

#[test]
fn decoding_starts_at_any_sample() {
    // Frames of 301 samples; the last has 198.
    let data = load("v399-frames.ape");
    let (_, whole) = decode(&data, 1, 0).unwrap();
    for from in [1, 300, 301, 302, 601, 602, 799, 800, 5000, u64::MAX] {
        for threads in [1, 2] {
            let (_, bytes) = decode(&data, threads, from).unwrap();
            let at = usize::try_from(from)
                .unwrap_or(usize::MAX)
                .saturating_mul(8);
            assert_eq!(bytes, whole[at.min(whole.len())..], "{from}");
        }
    }
}

#[test]
fn a_damaged_frame_is_stepped_over_and_a_file_of_them_fails() {
    let data = load("v399-frames.ape");
    let (_, whole) = decode(&data, 1, 0).unwrap();
    // The second of the three frames starts where the seek table's second entry says.
    let starts: Vec<usize> = data[76..88]
        .chunks(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .collect();
    let mut damaged = data.clone();
    damaged[starts[1] + 100] ^= 1;
    for threads in [1, 3] {
        let (_, bytes) = decode(&damaged, threads, 0).unwrap();
        assert_eq!(bytes[..301 * 8], whole[..301 * 8]);
        assert_eq!(bytes[301 * 8..], whole[602 * 8..]);
    }
    for &start in &starts {
        damaged[start + 100] ^= 2;
    }
    for threads in [1, 3] {
        let failed = decode(&damaged, threads, 0);
        assert!(matches!(failed, Err(Error::Invalid { .. })), "{failed:?}");
    }
}

#[test]
fn a_cut_file_gives_its_whole_frames() {
    let data = load("v399-frames.ape");
    let (_, whole) = decode(&data, 1, 0).unwrap();
    let cut = &data[..data.len() - 400];
    for threads in [1, 3] {
        let (_, bytes) = decode(cut, threads, 0).unwrap();
        assert_eq!(bytes, whole[..602 * 8]);
    }
}

#[test]
fn what_isnt_decoded_is_refused() {
    let data = load("stereo16-2.ape");
    let with = |at: usize, value: u8| {
        let mut data = data.clone();
        data[at] = value;
        read(data.as_slice(), &Limits::default()).map(|f| f.info)
    };
    // Version 3.92, then a level of 2001.
    assert!(matches!(with(4, 0x50), Err(Error::Unsupported { .. })));
    assert!(matches!(with(52, 0xD1), Err(Error::Unsupported { .. })));
    // No frames, no channels, 20 bits, a last frame longer than the others, and a descriptor
    // of 51 bytes.
    for (at, value) in [(64, 0), (70, 0), (68, 20), (63, 1), (8, 51)] {
        let read = with(at, value);
        assert!(matches!(read, Err(Error::Invalid { .. })), "{at}: {read:?}");
    }
    assert!(read(&b"RIFF"[..], &Limits::default()).is_err());
    assert!(read(&data[..60], &Limits::default()).is_err());
}
