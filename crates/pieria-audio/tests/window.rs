//! Decoding from near a time (`each_block_from`): where Matroska's cues and MP4's sample tables
//! say to start reading, and where each block sits, checked on a ramp at 4,410 Hz whose every
//! sample is its place in the stream, in FLAC frames of 512 samples (116.1 ms, so Matroska's
//! millisecond times are a sample or two off).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block_at_cluster, each_block_from, each_block_placed};
use pieria_core::{Error, Limits};

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The ramp's sample at `position`: it rises by one from -15000 and starts again after 30000.
fn ramp(position: i64) -> i32 {
    (position.rem_euclid(30_000) - 15_000) as i32
}

/// Each block's position and first sample, decoding `data` from `from_ns`.
fn blocks(data: &[u8], from_ns: u64) -> Vec<(i64, i32, usize)> {
    let mut out = Vec::new();
    each_block_from(
        data,
        None,
        &Limits::default(),
        from_ns,
        |_| {},
        |audio, _, at| {
            let Audio::Int(b) = audio else {
                panic!("FLAC decodes to integers")
            };
            out.push((at, b.samples[0], b.len));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn every_block_sits_where_its_samples_say() {
    for name in ["pcm-ramp.mka", "pcm-ramp.mp4"] {
        let data = read(name);
        for from_ns in [
            0,
            1_250_000_000,
            2_345_000_000,
            3_500_000_000,
            4_999_000_000,
        ] {
            let blocks = blocks(&data, from_ns);
            assert!(!blocks.is_empty(), "{name} from {from_ns}");
            let settled = blocks[0].0 + 4_410;
            for &(at, first, _) in &blocks {
                // Within Matroska's precision, half a millisecond, from the first; exact once
                // a second of blocks' times has narrowed it down. MP4's times are samples.
                let off = (i64::from(first) - i64::from(ramp(at))).abs();
                let within = if name.ends_with(".mka") && at < settled {
                    2
                } else {
                    0
                };
                assert!(
                    off <= within,
                    "{name} from {from_ns}, block at {at}: {off} off"
                );
            }
            // Blocks follow on from one another, once settled.
            for pair in blocks.windows(2).filter(|p| p[0].0 >= settled) {
                assert_eq!(
                    pair[0].0 + pair[0].2 as i64,
                    pair[1].0,
                    "{name} from {from_ns}"
                );
            }
        }
    }
}

#[test]
fn frames_of_one_length_sit_exactly_from_the_first() {
    // A frame of 512 samples has only one place within half a millisecond, 2.2 samples.
    let data = read("pcm-ramp.mka");
    for from_ns in (15..50).map(|tenth| tenth * 100_000_000) {
        for (at, first, _) in blocks(&data, from_ns) {
            assert_eq!(first, ramp(at), "from {from_ns}, block at {at}");
        }
    }
}

#[test]
fn reading_starts_near_the_time_asked_for() {
    for name in ["pcm-ramp.mka", "pcm-ramp.mp4"] {
        let data = read(name);
        // From the start, the first block is the stream's first.
        assert_eq!(blocks(&data, 0)[0].0, 0, "{name}");
        // From 3.5 s, reading starts a second or so before it, not at the start: at the
        // cluster or sample at or before 2.5 s, Matroska's clusters a second long.
        let first = blocks(&data, 3_500_000_000)[0].0;
        assert!(
            first > 0 && first <= 2_500 * 4_410 / 1_000,
            "{name}: {first}"
        );
        assert!(first >= 1_400 * 4_410 / 1_000, "{name}: {first}");
    }
}

/// Every sample of channel 0 decoded from `from_ns`, by its position.
fn by_position(data: &[u8], from_ns: u64) -> std::collections::BTreeMap<i64, f32> {
    let mut out = std::collections::BTreeMap::new();
    each_block_from(
        data,
        None,
        &Limits::default(),
        from_ns,
        |_| {},
        |audio, _, at| {
            let Audio::Float(b) = audio else {
                panic!("lossy codecs decode to floats")
            };
            for (i, &x) in b.channel(0).unwrap().iter().enumerate() {
                out.insert(at + i as i64, x);
            }
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn lossy_windows_sit_where_decoding_from_the_start_puts_them() {
    // AAC timed from its priming before 0 (a millisecond time 16 samples off its frame) and Opus
    // whose delay rounds to the millisecond: a second after a seek to the cluster before 3.5 s,
    // each sample sits where decoding from the start puts it.
    for name in ["window-aac.mka", "window-opus.mka"] {
        let data = read(name);
        let whole = by_position(&data, 0);
        let seeked = by_position(&data, 3_500_000_000);
        let first = *seeked.keys().next().unwrap();
        assert!(first > 48_000, "{name}: the seek read from {first}");
        let (mut worst, mut compared) = (0f32, 0);
        for (at, x) in seeked.range(3 * 48_000..4 * 48_000) {
            worst = worst.max((x - whole[at]).abs());
            compared += 1;
        }
        assert_eq!(compared, 48_000, "{name}");
        // AAC's frames overlap only their neighbours: bit for bit. Opus's state settles within
        // the second of pre-roll, to well under a 16-bit step.
        assert!(worst < 1e-5, "{name}: {worst}");
    }
}

/// `data`, a Matroska file, with every cue's cluster position (CueClusterPosition, 0xF1)
/// set by `to` from what it was.
fn with_cues(data: &[u8], to: impl Fn(u64) -> u64) -> Vec<u8> {
    let mut out = data.to_vec();
    let cues = data
        .windows(4)
        .position(|w| w == [0x1C, 0x53, 0xBB, 0x6B])
        .unwrap();
    let mut at = cues;
    while let Some(i) = out[at..].iter().position(|&b| b == 0xF1) {
        let i = at + i;
        let size = usize::from(out[i + 1] & 0x7F);
        // A one-byte size (0x80 | n) and n bytes of value.
        if out[i + 1] & 0x80 == 0 || size == 0 || size > 8 || i + 2 + size > out.len() {
            at = i + 1;
            continue;
        }
        let value = out[i + 2..i + 2 + size]
            .iter()
            .fold(0u64, |n, &b| n << 8 | u64::from(b));
        let new = to(value).min((1 << (8 * size as u32)) - 1);
        for k in 0..size {
            out[i + 2 + k] = (new >> (8 * (size - 1 - k))) as u8;
        }
        at = i + 2 + size;
    }
    out
}

#[test]
fn cues_that_dont_hold_mean_decoding_from_the_start() {
    let data = read("pcm-ramp.mka");
    let good = blocks(&data, 3_500_000_000);
    for (what, bad) in [
        ("past the end", with_cues(&data, |_| 1 << 30)),
        ("inside a cluster", with_cues(&data, |v| v + 3)),
        ("before the first cluster", with_cues(&data, |_| 0)),
    ] {
        let read = blocks(&bad, 3_500_000_000);
        assert_eq!(read[0].0, 0, "{what}: read from the start");
        // The same samples, in the same places, past the window's start.
        let tail = |b: &[(i64, i32, usize)]| -> Vec<(i64, i32)> {
            b.iter()
                .filter(|x| x.0 >= 3_500 * 4_410 / 1_000)
                .map(|x| (x.0, x.1))
                .collect()
        };
        assert_eq!(tail(&read), tail(&good), "{what}");
    }
}

#[test]
fn an_empty_edit_starts_the_stream_late() {
    // The ramp after an empty edit of 0.5 s: sample n of the stream sits at n + 2,205.
    let data = read("pcm-ramp-late.mp4");
    for from_ns in [0, 1_500_000_000, 3_000_000_000] {
        let blocks = blocks(&data, from_ns);
        for &(at, first, _) in &blocks {
            assert_eq!(first, ramp(at - 2_205), "from {from_ns}, block at {at}");
        }
    }
}

#[test]
fn lossy_frames_follow_the_track_s_own_first_block() {
    // AAC starting half a second after the picture: its frames' starts aren't on a grid from
    // the timeline's 0 (they were 16 samples off before), so seeked windows follow the first
    // block.
    let data = read("window-aac-late.mkv");
    let whole = by_position(&data, 0);
    for from_ns in [3_500_000_000, 4_200_000_000] {
        let seeked = by_position(&data, from_ns);
        let first = *seeked.keys().next().unwrap();
        assert!(first > 48_000, "from {from_ns}: read from {first}");
        let start = i64::try_from(from_ns / 1_000_000 * 48).unwrap();
        let mut worst = 0f32;
        for (at, x) in seeked.range(start..start + 24_000) {
            worst = worst.max((x - whole[at]).abs());
        }
        assert!(worst < 1e-5, "from {from_ns}: {worst}");
    }
}

/// Eight seconds of TrueHD in Matroska, past the first cluster's five: the half second of
/// `truehd.mka` over again, each access unit of 40 samples in a block timed to the nearest
/// millisecond.
fn truehd_blocks() -> Vec<u8> {
    let (file, limits) = (read("truehd.mka"), Limits::default());
    let mkv = pieria_mkv::read(file.as_slice(), &limits).unwrap();
    let mut units = Vec::new();
    pieria_mkv::each_frame(file.as_slice(), &mkv, &[1], None, &limits, |frame| {
        units.push(frame);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let contents = pieria_mkv::Contents {
        tracks: &mkv.tracks,
        duration_ns: Some(8_000_000_000),
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        chapters: &[],
        tags: &[],
    };
    let out = std::io::Cursor::new(Vec::new());
    let mut writer = pieria_mkv::Writer::new(out, &contents, &limits).unwrap();
    for (n, unit) in units.iter().cycle().take(16 * units.len()).enumerate() {
        let mut frame = unit.clone();
        frame.timestamp = (n as i64 * 40 + 24) / 48;
        writer.frame(frame).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// Every sample of channel 0 of a lossless stream decoded from `from_ns`, by its position.
fn whole_numbers(data: &[u8], from_ns: u64) -> std::collections::BTreeMap<i64, i32> {
    let mut out = std::collections::BTreeMap::new();
    each_block_from(
        data,
        None,
        &Limits::default(),
        from_ns,
        |_| {},
        |audio, _, at| {
            let Audio::Int(b) = audio else {
                panic!("TrueHD decodes to integers")
            };
            for (i, &x) in b.channel(0).unwrap().iter().enumerate() {
                out.insert(at + i as i64, x);
            }
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

#[test]
fn truehd_windows_sit_on_their_access_units() {
    // The rounded times of 40-sample units are up to 24 samples after them and 16 before, so
    // the middle of what they allow is 4 samples off; the units' own grid isn't.
    let half = whole_numbers(&read("truehd.mka"), 0);
    let seeked = whole_numbers(&truehd_blocks(), 7_000_000_000);
    let first = *seeked.keys().next().unwrap();
    assert!(first > 48_000, "the seek read from {first}");
    // Inside one half second: the unit where the stream starts over doesn't decode.
    let settled = 340_800..355_200;
    assert_eq!(seeked.range(settled.clone()).count(), 14_400);
    for (at, x) in seeked.range(settled) {
        assert_eq!(*x, half[&(at % 24_000)], "at {at}");
    }
}

#[test]
fn a_cluster_gives_the_blocks_that_follow_it() {
    let data = read("pcm-ramp.mka");
    let all = blocks(&data, 0);
    let id = [0x1F, 0x43, 0xB6, 0x75];
    let clusters: Vec<u64> = (0..data.len() - 4)
        .filter(|&i| data[i..i + 4] == id)
        .map(|i| i as u64)
        .collect();
    assert!(clusters.len() > 2);
    let from = |source: &[u8], at| {
        let mut out = Vec::new();
        each_block_at_cluster(source, 0, &Limits::default(), at, |audio, _, at| {
            let Audio::Int(b) = audio else {
                panic!("FLAC decodes to integers")
            };
            out.push((at, b.samples[0], b.len));
            Ok(ControlFlow::Continue(()))
        })
        .map(|_| out)
    };
    let mut last = usize::MAX;
    for &cluster in &clusters {
        let part = from(&data, cluster).unwrap();
        // The same samples as the whole's last blocks, each where the whole puts it or, by
        // Matroska's milliseconds, next to it.
        assert!(part.len() < last && !part.is_empty());
        last = part.len();
        for (a, b) in part.iter().zip(&all[all.len() - part.len()..]) {
            assert_eq!((a.1, a.2), (b.1, b.2));
            assert!((a.0 - b.0).abs() <= 3, "{a:?} {b:?}");
        }
    }
    let other = from(&read("pcm-ramp.mp4"), 0);
    assert!(matches!(other, Err(Error::Unsupported { .. })), "{other:?}");
}

#[test]
fn blocks_after_packets_that_are_lost_sit_where_their_times_put_them() {
    let clean = include_bytes!("files/ac3.ts").as_slice();
    let limits = Limits::default();
    let placed = |file: &[u8]| {
        let mut all = Vec::new();
        each_block_placed(file, 0, &limits, 0, |audio, _, at| {
            all.push((at, audio.len()));
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        all
    };
    let mut counted = Vec::new();
    each_block_from(
        clean,
        None,
        &limits,
        0,
        |_| {},
        |audio, _, at| {
            counted.push((at, audio.len()));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    let whole = placed(clean);
    assert_eq!(whole, counted, "one and the same where nothing is lost");
    // The middle fifth, in whole packets.
    let packets = clean.len() / 188;
    let mut hole = clean.to_vec();
    hole[packets * 2 / 5 * 188..packets * 3 / 5 * 188].fill(0);
    let left = placed(&hole);
    assert!(left.len() < whole.len());
    assert_eq!(left.last(), whole.last());
    let gaps = left.windows(2).filter(|w| w[1].0 > w[0].0 + w[0].1 as i64);
    assert_eq!(gaps.count(), 1);
    // Other files have no such times.
    let other = include_bytes!("files/aac.aac").as_slice();
    assert!(
        each_block_placed(other, 0, &limits, 0, |_, _, _| Ok(
            ControlFlow::Continue(())
        ))
        .is_err()
    );
}
