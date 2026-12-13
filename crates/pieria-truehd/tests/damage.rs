//! Damage to the test files `tests/files/make.sh` makes, done in memory: whatever a damaged
//! stream decodes to is exact or refused, never wrong.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_core::Error;
use pieria_truehd::Decoder;

fn file(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Each access unit's start, length and decoded samples, or its error.
type Units = Vec<(usize, usize, Result<Vec<i32>, Error>)>;

/// Decodes `data` a unit at a time; after a unit that fails, the next starts where its own
/// header says it ends, as the clean stream's units do.
fn decode(data: &[u8], lengths: Option<&[usize]>) -> Units {
    let mut decoder = Decoder::new();
    let mut units = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let rest = &data[at..];
        let i = units.len();
        let (result, len) = match decoder.decode(rest) {
            Ok((frame, used)) => (Ok(frame.block.samples.to_vec()), used),
            Err(e) => (Err(e), lengths.unwrap()[i]),
        };
        units.push((at, len, result));
        at += len;
    }
    units
}

/// The units of the clean file.
fn clean(name: &str) -> Units {
    let units = decode(&file(name), None);
    assert!(units.iter().all(|u| u.2.is_ok()));
    units
}

/// The units of `data`, which is `name` damaged in place, checked against the clean decode:
/// each is either refused or decodes to the clean samples. Says which were refused.
fn refused(name: &str, data: &[u8]) -> Vec<usize> {
    let clean = clean(name);
    let lengths: Vec<usize> = clean.iter().map(|u| u.1).collect();
    let damaged = decode(data, Some(&lengths));
    let mut refused = Vec::new();
    for (i, (unit, good)) in damaged.iter().zip(&clean).enumerate() {
        match &unit.2 {
            Ok(samples) => assert_eq!(samples, good.2.as_ref().unwrap(), "{name}: unit {i}"),
            Err(_) => refused.push(i),
        }
    }
    refused
}

/// The bit-at-a-time CRC of Dolby's description (section 4.6.7).
fn segment_crc(data: &[u8]) -> u8 {
    let mut crc = 0xA2u32;
    for byte in data {
        for i in (0..8).rev() {
            crc = (crc << 1) | u32::from((byte >> i) & 1);
            if crc & 0x100 != 0 {
                crc ^= 0x163;
            }
        }
    }
    crc as u8
}

#[test]
fn refuses_the_units_after_damage_until_a_restart() {
    for name in ["mono44.thd", "stereo16.thd"] {
        let units = clean(name);
        let mut data = file(name);
        // A byte well inside unit 3's segment.
        let (at, len, _) = units[3];
        data[at + len - 6] ^= 0x10;
        assert_eq!(refused(name, &data), (3..16).collect::<Vec<_>>(), "{name}");
    }
    // Damage to a unit with a restart header spoils the units up to the next one.
    for name in ["mono44.thd", "surround24.thd"] {
        let units = clean(name);
        let mut data = file(name);
        let (at, len, _) = units[16];
        data[at + len - 6] ^= 0x10;
        let expected: Vec<usize> = (16..32).collect();
        assert_eq!(refused(name, &data), expected, "{name}");
    }
}

#[test]
fn a_failed_lossless_check_reports_the_units_before_and_decodes_on() {
    let name = "surround24.thd";
    let units = clean(name);
    // A sample changed in unit 3 with its segment's parity and CRC made right: only the
    // lossless check of the next restart (unit 16) can tell.
    let mut data = file(name);
    let (at, len, _) = units[3];
    data[at + len - 12] ^= 0x01;
    let damaged = with_fixed_checks(&data, &units, 3);
    let clean_units = clean(name);
    let lengths: Vec<usize> = clean_units.iter().map(|u| u.1).collect();
    let decoded = decode(&damaged, Some(&lengths));
    assert!(decoded[16].2.is_err(), "unit 16's lossless check");
    for i in 17..decoded.len() {
        assert_eq!(
            decoded[i].2.as_ref().unwrap(),
            clean_units[i].2.as_ref().unwrap(),
            "unit {i}"
        );
    }
    // Two valid streams one after the other: the second's first check fails, and the rest of
    // it decodes as on its own.
    let once = file(name);
    let twice = [once.clone(), once].concat();
    let lengths: Vec<usize> = units.iter().chain(&units).map(|u| u.1).collect();
    let decoded = decode(&twice, Some(&lengths));
    let n = units.len();
    assert!(decoded[n].2.is_err());
    for i in 1..n {
        assert_eq!(
            decoded[n + i].2.as_ref().unwrap(),
            units[i].2.as_ref().unwrap(),
            "unit {i}"
        );
    }
}

/// `data` with access unit `i`'s substream parity and CRC made right for its changed bytes,
/// the unit having one substream whose segment runs from after its directory to its checks.
fn with_fixed_checks(data: &[u8], units: &Units, i: usize) -> Vec<u8> {
    let mut data = data.to_vec();
    let (at, len, _) = units[i];
    let major = data[at + 4..at + 8] == [0xF8, 0x72, 0x6F, 0xBA];
    // Two substreams in a 5.1 stream from ffmpeg: find each segment through the directory.
    let directory = at + 4 + if major { 28 } else { 0 };
    let substreams = 2;
    let start = directory + 2 * substreams;
    let mut from = start;
    for s in 0..substreams {
        let entry = u16::from_be_bytes([data[directory + 2 * s], data[directory + 2 * s + 1]]);
        let end = start + 2 * usize::from(entry & 0x0FFF);
        let seg = &data[from..end - 2];
        let parity = seg.iter().fold(0xA9u8, |p, b| p ^ b);
        let crc = segment_crc(seg);
        data[end - 2] = parity;
        data[end - 1] = crc;
        from = end;
    }
    assert!(from <= at + len);
    data
}
