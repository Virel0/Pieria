#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// Units of the types named, by their two-byte headers and a byte of payload.
const VPS: &[u8] = &[0x40, 0x01, 0x0C];
const SPS: &[u8] = &[0x42, 0x01, 0x01];
const PPS: &[u8] = &[0x44, 0x01, 0xC1];
const SEI: &[u8] = &[0x4E, 0x01, 0x05];
const AUD_UNIT: &[u8] = &[0x46, 0x01, 0x50];
const IDR: &[u8] = &[0x28, 0x01, 0xAF];
const CRA: &[u8] = &[0x2A, 0x01, 0xAF];
const TRAIL: &[u8] = &[0x02, 0x01, 0xD0];

/// A record with 4-byte lengths and arrays of a VPS, an SPS, a PPS and an SEI message, as x265's
/// records in Matroska hold them.
fn record() -> Vec<u8> {
    let mut r = vec![1, 0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x1E];
    r.extend_from_slice(&[0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 4]);
    for (kind, unit) in [(32, VPS), (33, SPS), (34, PPS), (39, SEI)] {
        r.extend_from_slice(&[0x80 | kind, 0, 1, 0, unit.len() as u8]);
        r.extend_from_slice(unit);
    }
    r
}

/// A frame of `units` with 4-byte lengths.
fn frame(units: &[&[u8]]) -> Vec<u8> {
    units
        .iter()
        .flat_map(|u| [(u.len() as u32).to_be_bytes().to_vec(), u.to_vec()].concat())
        .collect()
}

/// The access unit `units` become, as the units it holds, each checked to follow a 4-byte
/// start code.
fn convert(units: &[&[u8]], keyframe: bool) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    AnnexB::new(&record())
        .unwrap()
        .convert(&frame(units), keyframe, &mut out)
        .unwrap();
    let mut found = Vec::new();
    let mut rest = out.as_slice();
    while let Some(at) = rest.windows(4).position(|w| w == START) {
        rest = &rest[at + 4..];
        let end = rest
            .windows(4)
            .position(|w| w == START)
            .unwrap_or(rest.len());
        found.push(rest[..end].to_vec());
    }
    assert_eq!(
        found.iter().map(|u| u.len() + 4).sum::<usize>(),
        out.len(),
        "nothing but units after 4-byte start codes"
    );
    found
}

fn units(list: &[&[u8]]) -> Vec<Vec<u8>> {
    list.iter().map(|u| u.to_vec()).collect()
}

#[test]
fn keyframes_get_a_delimiter_and_the_records_units_once_when_they_have_neither() {
    // x265's keyframes in Matroska: the slice alone, its parameter sets in the record.
    assert_eq!(
        convert(&[IDR], true),
        units(&[AUD_UNIT, VPS, SPS, PPS, SEI, IDR])
    );
    assert_eq!(
        convert(&[CRA], true),
        units(&[AUD_UNIT, VPS, SPS, PPS, SEI, CRA])
    );
    // Two slices: the record's units before the first only.
    assert_eq!(
        convert(&[IDR, IDR], true),
        units(&[AUD_UNIT, VPS, SPS, PPS, SEI, IDR, IDR])
    );
}

#[test]
fn the_records_units_go_before_the_frames_own_sets_in_an_irap_picture() {
    // x265's repeat-headers, sets equal to the record's: two copies, as ffmpeg writes.
    assert_eq!(
        convert(&[VPS, SPS, PPS, SEI, IDR], true),
        units(&[AUD_UNIT, VPS, SPS, PPS, SEI, VPS, SPS, PPS, SEI, IDR])
    );
}

#[test]
fn a_frame_with_its_own_delimiter_gets_the_records_units_before_it() {
    // A frame starting with a delimiter doesn't start with the record's units: they go first,
    // and again before the slice.
    assert_eq!(
        convert(&[AUD_UNIT, IDR], true),
        units(&[VPS, SPS, PPS, SEI, AUD_UNIT, VPS, SPS, PPS, SEI, IDR])
    );
    assert_eq!(
        convert(&[AUD_UNIT, VPS, SPS, PPS, SEI, IDR], true),
        units(&[
            VPS, SPS, PPS, SEI, AUD_UNIT, VPS, SPS, PPS, SEI, VPS, SPS, PPS, SEI, IDR
        ])
    );
}

#[test]
fn other_frames_get_only_a_delimiter_if_they_lack_one() {
    assert_eq!(convert(&[TRAIL], false), units(&[AUD_UNIT, TRAIL]));
    assert_eq!(
        convert(&[AUD_UNIT, TRAIL], false),
        units(&[AUD_UNIT, TRAIL])
    );
    assert_eq!(
        convert(&[TRAIL, TRAIL], false),
        units(&[AUD_UNIT, TRAIL, TRAIL])
    );
}

#[test]
fn refuses_a_frame_without_units_and_a_record_it_cant_read() {
    let mut out = Vec::new();
    let mut annex_b = AnnexB::new(&record()).unwrap();
    assert!(annex_b.convert(&[], true, &mut out).is_err());
    assert!(annex_b.convert(&[0, 0, 0, 9, 1], true, &mut out).is_err());
    assert!(AnnexB::new(&[2, 1, 0x60]).is_err());
}

/// Hex as bytes.
fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn a_frames_own_sets_win_over_the_records() {
    // x265's sets, as Pieria's record for an AVI file holds them; then another SPS and PPS of
    // the same IDs, as a second stream joined to the first brings in its IDR picture.
    let vps = hex("40010c01ffff01600000030090000003000003001e959409");
    let sps =
        hex("42010101600000030090000003000003001ea020831659596e4caf016808000003000800000300c840");
    let pps = hex("4401c173d089");
    let mut new_sps = sps.clone();
    *new_sps.last_mut().unwrap() ^= 0x10;
    let new_pps = hex("4401c173d08a");
    let mut record = vec![1, 0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x1E];
    record.extend_from_slice(&[0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3]);
    for (kind, unit) in [(32u8, &vps), (33, &sps), (34, &pps)] {
        record.extend_from_slice(&[0x80 | kind, 0, 1, 0, unit.len() as u8]);
        record.extend_from_slice(unit);
    }
    let mut annex_b = AnnexB::new(&record).unwrap();
    let run = |annex_b: &mut AnnexB, units: &[&[u8]]| {
        let mut out = Vec::new();
        annex_b.convert(&frame(units), true, &mut out).unwrap();
        out
    };
    let annex = |units: &[&[u8]]| -> Vec<u8> {
        units
            .iter()
            .flat_map(|u| [&START[..], u].concat())
            .collect()
    };
    // The same sets as the record's: both copies, as ffmpeg writes them.
    assert_eq!(
        run(&mut annex_b, &[&vps, &sps, &pps, IDR]),
        annex(&[AUD_UNIT, &vps, &sps, &pps, &vps, &sps, &pps, IDR])
    );
    // Other sets of the same IDs: the record's SPS and PPS left out, so none comes stale
    // after them; its VPS, the same as the frame's, kept.
    assert_eq!(
        run(&mut annex_b, &[&vps, &new_sps, &new_pps, IDR]),
        annex(&[AUD_UNIT, &vps, &vps, &new_sps, &new_pps, IDR])
    );
    // With the frame's own delimiter first: the record's units it keeps go before it too.
    assert_eq!(
        run(&mut annex_b, &[AUD_UNIT, &new_sps, &new_pps, CRA]),
        annex(&[&vps, AUD_UNIT, &vps, &new_sps, &new_pps, CRA])
    );
    // A frame without sets of its own takes the whole record again.
    assert_eq!(
        run(&mut annex_b, &[IDR]),
        annex(&[AUD_UNIT, &vps, &sps, &pps, IDR])
    );
}
