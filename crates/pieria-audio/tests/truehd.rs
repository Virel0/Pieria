//! TrueHD streams damaged in memory, decoded whole: damage is stepped over and never ends the
//! stream early, and a form never observed is refused in a raw stream as in a container.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};

fn read(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// Samples per channel decoded from `data`, or the error.
fn samples(data: &Vec<u8>) -> Result<u64, Error> {
    each_block(data, None, &Limits::default(), |audio, _| {
        assert!(matches!(audio, Audio::Int(_)));
        Ok(ControlFlow::Continue(()))
    })
    .map(|d| d.samples)
}

/// Where each access unit of a raw stream starts.
fn starts(data: &[u8]) -> Vec<usize> {
    let mut at = 0;
    let mut starts = Vec::new();
    while let Some(&[a, b]) = data.get(at..at + 2) {
        starts.push(at);
        at += ((usize::from(a & 0x0F) << 8) | usize::from(b)) * 2;
    }
    starts
}

/// The CRC Dolby's description gives a major sync (x^16 + x^5 + x^3 + x^2 + 1, from zero, a bit
/// at a time).
fn major_sync_crc(data: &[u8]) -> u16 {
    let mut crc = 0u32;
    for byte in data {
        for i in (0..8).rev() {
            crc = (crc << 1) | u32::from((byte >> i) & 1);
            if crc & 0x1_0000 != 0 {
                crc ^= 0x1_002D;
            }
        }
    }
    crc as u16
}

#[test]
fn damage_in_a_raw_stream_loses_units_up_to_the_next_restart_only() {
    let clean = read("truehd.thd");
    assert_eq!(samples(&clean).unwrap(), 24_000);
    // A byte inside unit 16, which has a restart header: the units up to unit 32's are lost.
    let mut data = clean.clone();
    data[912] ^= 0x10;
    let starts = starts(&clean);
    let unit = starts.iter().rposition(|&s| s <= 912).unwrap();
    let next_restart = (unit / 16 + 1) * 16;
    let lost = (next_restart - unit) as u64 * 40;
    assert_eq!(samples(&data).unwrap(), 24_000 - lost);
    // A broken major sync: its unit and those after it up to the next one are lost.
    let mut data = clean.clone();
    data[starts[16] + 20] ^= 0x01;
    assert_eq!(samples(&data).unwrap(), 24_000 - 16 * 40);
}

#[test]
fn a_form_not_observed_is_refused_in_a_raw_stream() {
    let clean = read("truehd.thd");
    let mut data: Vec<u8> = clean
        .iter()
        .copied()
        .cycle()
        .take(clean.len() * 12)
        .collect();
    // The fourth major sync says its 8-channel presentation is carried in substreams 0 and 2:
    // the CRC made right, so that it is no damage.
    let majors: Vec<usize> = starts(&data)
        .into_iter()
        .filter(|&s| data[s + 4..s + 8] == [0xF8, 0x72, 0x6F, 0xBA])
        .collect();
    let sync = majors[3] + 4;
    data[sync + 17] = 0x54;
    let crc = major_sync_crc(&data[sync..sync + 26]);
    data[sync + 26..sync + 28].copy_from_slice(&crc.to_be_bytes());
    assert!(matches!(samples(&data), Err(Error::Unsupported { .. })));
}

#[test]
fn a_damaged_signature_in_a_container_is_damage_not_a_new_form() {
    for name in ["truehd.mka", "truehd.mp4"] {
        let mut data = read(name);
        let sync = data
            .windows(4)
            .position(|w| w == [0xF8, 0x72, 0x6F, 0xBA])
            .unwrap();
        data[sync + 8] ^= 0x01;
        let decoded = samples(&data).unwrap();
        assert!(decoded > 20_000 && decoded < 24_000, "{name}: {decoded}");
    }
}

#[test]
fn a_failed_lossless_check_in_a_raw_stream_loses_its_unit_only() {
    // Two streams one after the other: the second's first restart header checks the samples
    // before it, which are the first stream's, and fails. Only that unit is lost.
    let once = read("truehd.thd");
    let twice = [once.clone(), once].concat();
    assert_eq!(samples(&twice).unwrap(), 48_000 - 40);
}
