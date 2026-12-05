use super::*;

const SPS_UNIT: &[u8] = &[0x67, 0x64, 0x00, 0x0A];
const PPS_UNIT: &[u8] = &[0x68, 0xEB];

/// A record with 4-byte lengths (or `size`), one SPS and one PPS.
fn record(size: u8) -> Vec<u8> {
    let mut r = vec![1, 0x64, 0, 0x0A, 0xFC | (size - 1), 0xE1, 0, 4];
    r.extend_from_slice(SPS_UNIT);
    r.extend_from_slice(&[1, 0, 2]);
    r.extend_from_slice(PPS_UNIT);
    r
}

/// A frame of `units` with 4-byte lengths.
fn frame(units: &[&[u8]]) -> Vec<u8> {
    units
        .iter()
        .flat_map(|u| [(u.len() as u32).to_be_bytes().to_vec(), u.to_vec()].concat())
        .collect()
}

/// The start code lengths and NAL unit types of an Annex B access unit.
fn layout(au: &[u8]) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    for i in 0..au.len().saturating_sub(3) {
        if au[i..i + 3] == [0, 0, 1] {
            let long = i > 0 && au[i - 1] == 0;
            out.push((if long { 4 } else { 3 }, au[i + 3] & 0x1F));
        }
    }
    out
}

fn convert(units: &[&[u8]], keyframe: bool) -> Vec<u8> {
    let mut out = Vec::new();
    AnnexB::new(&record(4))
        .unwrap()
        .convert(&frame(units), keyframe, &mut out)
        .unwrap();
    out
}

const SEI: &[u8] = &[0x06, 0x05, 0x01, 0x80];
const IDR: &[u8] = &[0x65, 0x88, 0x84];
const I_SLICE: &[u8] = &[0x41, 0x9A];
const P_SLICE: &[u8] = &[0x41, 0x9E];
const AUD_UNIT: &[u8] = &[0x09, 0x10];

/// A frame's units, whether it's a keyframe, and the start code lengths and unit types the
/// access unit made from it has.
type Case<'a> = (&'a [&'a [u8]], bool, &'a [(usize, u8)]);

#[test]
fn lays_out_access_units_as_ffmpeg_does() {
    // Each case as ffmpeg's chunks had it, from frames x264 wrote.
    let cases: [Case; 7] = [
        // The first IDR, with x264's SEI: the parameter sets before the frame and again
        // before the IDR slice.
        (
            &[SEI, IDR],
            true,
            &[(4, 9), (4, 7), (4, 8), (4, 6), (4, 7), (4, 8), (3, 5)],
        ),
        // A later IDR: the parameter sets put before its slice, so none added before it.
        (&[IDR], true, &[(4, 9), (4, 7), (4, 8), (3, 5)]),
        // An open-GOP keyframe: an I slice after a recovery point SEI.
        (
            &[SEI, I_SLICE],
            true,
            &[(4, 9), (4, 7), (4, 8), (4, 6), (3, 1)],
        ),
        // Other frames: a delimiter and their units.
        (&[P_SLICE, P_SLICE], false, &[(4, 9), (4, 1), (3, 1)]),
        // Frames with their own delimiter get none added, so the parameter sets come first.
        (
            &[AUD_UNIT, IDR],
            true,
            &[(4, 7), (4, 8), (4, 9), (4, 7), (4, 8), (3, 5)],
        ),
        (&[AUD_UNIT, P_SLICE], false, &[(4, 9), (3, 1)]),
        // Frames with their own parameter sets, as x264's repeated headers.
        (
            &[SPS_UNIT, PPS_UNIT, IDR],
            true,
            &[(4, 9), (4, 7), (4, 8), (3, 5)],
        ),
    ];
    for (units, keyframe, expected) in cases {
        assert_eq!(layout(&convert(units, keyframe)), expected, "{units:02x?}");
    }
}

#[test]
fn keeps_each_unit_whole_after_its_start_code() {
    let au = convert(&[SEI, IDR], true);
    let units = pieria_headers::nal::annex_b(&au);
    assert_eq!(
        units,
        [
            &DELIMITER[4..],
            SPS_UNIT,
            PPS_UNIT,
            SEI,
            SPS_UNIT,
            PPS_UNIT,
            IDR
        ]
    );
}

#[test]
fn reads_shorter_lengths() {
    let mut annex_b = AnnexB::new(&record(2)).unwrap();
    let mut out = Vec::new();
    annex_b
        .convert(&[0, 3, 0x41, 0x9E, 0x01], false, &mut out)
        .unwrap();
    assert_eq!(out, [0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x41, 0x9E, 0x01]);
}

#[test]
fn refuses_empty_and_broken_frames_and_records() {
    let mut annex_b = AnnexB::new(&record(4)).unwrap();
    let mut out = Vec::new();
    assert!(annex_b.convert(&[], true, &mut out).is_err());
    assert!(
        annex_b
            .convert(&[0, 0, 0, 9, 0x41], false, &mut out)
            .is_err()
    );
    assert!(out.is_empty(), "nothing written for a refused frame");
    assert!(AnnexB::new(&[]).is_err());
    assert!(AnnexB::new(&[2, 0x64, 0, 0x0A, 0xFF, 0xE0, 0]).is_err());
}
