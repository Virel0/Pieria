//! Streams built field by field, as SMPTE ST 421:2013's tables lay their headers out.

use pieria_core::Limits;
use pieria_headers::nal::emulation_prevented;
use pieria_headers::vc1::{PictureType, Plane};

use super::*;
use crate::decode::{Codec, DecodeError};

mod place;

/// Packs (value, width) fields most significant bit first, padding the last byte with zeros.
fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, bit) in fields
        .iter()
        .flat_map(|&(value, width)| (0..width).rev().map(move |b| (value >> b) & 1 == 1))
        .enumerate()
    {
        if i % 8 == 0 {
            out.push(0);
        }
        if let Some(last) = out.last_mut() {
            *last |= u8::from(bit) << (7 - i % 8);
        }
    }
    out
}

/// A unit as pushed: its suffix, then `fields` and `tail` emulation prevented.
fn unit(suffix: u8, fields: &[(u64, u32)], tail: &[u8]) -> Vec<u8> {
    let mut payload = pack(fields);
    payload.extend_from_slice(tail);
    let mut out = vec![suffix];
    out.extend(emulation_prevented(&payload));
    out
}

/// A progressive 64x32 sequence header, `interlace` as given.
fn sequence(interlace: bool) -> Vec<u8> {
    let fields = [
        (3, 2), // PROFILE
        (2, 3), // LEVEL
        (1, 2), // COLORDIFF_FORMAT
        (0, 8), // post-processing indicators
        (0, 1), // POSTPROCFLAG
        (31, 12),
        (15, 12),
        (0, 1), // PULLDOWN
        (u64::from(interlace), 1),
        (0, 1), // TFCNTRFLAG
        (0, 1), // FINTERPFLAG
        (1, 1), // RESERVED
        (0, 1), // PSF
        (0, 1), // DISPLAY_EXT
        (0, 1), // HRD_PARAM_FLAG
    ];
    unit(0x0F, &fields, &[0x80])
}

/// An entry point with every tool off, `BROKEN_LINK` as given, and range mapping of luma.
fn entry(broken_link: bool, range_map_y: Option<u64>) -> Vec<u8> {
    // BROKEN_LINK, CLOSED_ENTRY, nine bits of tools, QUANTIZER, CODED_SIZE_FLAG.
    let mut fields = vec![(u64::from(broken_link), 1), (1, 1), (0, 9), (0, 2), (0, 1)];
    match range_map_y {
        Some(m) => fields.extend([(1, 1), (m, 3)]),
        None => fields.push((0, 1)),
    }
    fields.push((0, 1)); // RANGE_MAPUV_FLAG
    unit(0x0E, &fields, &[0x80])
}

/// A raw bitplane.
const RAW: [(u64, u32); 2] = [(0, 1), (0, 4)];

/// The macroblock data after each picture header, two zero bytes among them.
const BODY: [u8; 5] = [0x12, 0, 0, 1, 0x80];

/// A progressive frame of `kind` (I, P, B or skipped), with its header's length in bits.
fn frame(kind: PictureType) -> (Vec<u8>, u64) {
    let mut f: Vec<(u64, u32)> = match kind {
        PictureType::I => vec![(6, 3), (0, 1), (9, 5)],
        PictureType::P => vec![(0, 1), (0, 1), (9, 5), (1, 1)],
        PictureType::B => vec![(2, 2), (0, 1), (0, 3), (9, 5), (1, 1)],
        _ => vec![(15, 4)],
    };
    match kind {
        PictureType::I => f.extend(RAW.iter().chain(&[(0, 1), (0, 1), (0, 1)])),
        PictureType::P => f.extend(RAW.iter().chain(&[(0, 2), (0, 2), (0, 1), (0, 1)])),
        PictureType::B => f.extend(RAW.iter().chain(&RAW).chain(&[(0, 4), (0, 1), (0, 1)])),
        _ => {}
    }
    let bits = f.iter().map(|&(_, n)| u64::from(n)).sum();
    (unit(0x0D, &f, &BODY), bits)
}

/// Pushes `units`, then ends the stream, giving every step.
fn run(units: &[Vec<u8>]) -> Result<(Vec<Vc1Step>, Stream), DecodeError> {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (i, u) in units.iter().enumerate() {
        stream.set_tag(Some(i as u64));
        stream.push(u, &mut steps)?;
    }
    stream.finish(&mut steps)?;
    Ok((steps, stream))
}

/// Each step as (decode: slot, forward, backward) or (output: slot, order, tag).
#[derive(Debug, PartialEq, Eq)]
enum Did {
    Decode(u8, Option<u8>, Option<u8>),
    Output(u8, i32, Option<u64>),
}

fn did(steps: &[Vc1Step]) -> Vec<Did> {
    steps
        .iter()
        .map(|s| match s {
            Step::Decode(j) => Did::Decode(j.slot, j.forward, j.backward),
            Step::Output { slot, order, tag } => Did::Output(*slot, *order, *tag),
            Step::Conceal { .. } => panic!("VC-1 conceals nothing"),
        })
        .collect()
}

#[test]
fn puts_b_pictures_out_at_once_and_anchors_at_the_next() {
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::I).0,
        frame(PictureType::P).0,
        frame(PictureType::B).0,
        frame(PictureType::B).0,
        frame(PictureType::P).0,
    ];
    let (steps, stream) = run(&units).unwrap();
    assert_eq!(
        did(&steps),
        [
            Did::Decode(0, None, None),
            Did::Output(0, 0, Some(2)),
            Did::Decode(1, Some(0), None),
            Did::Decode(2, Some(0), Some(1)),
            Did::Output(2, 1, Some(4)),
            Did::Decode(2, Some(0), Some(1)),
            Did::Output(2, 2, Some(5)),
            Did::Output(1, 3, Some(3)),
            Did::Decode(0, Some(1), None),
            Did::Output(0, 4, Some(6)),
        ]
    );
    assert_eq!(stream.stats().pictures, 5);
}

#[test]
fn a_job_carries_the_frame_as_stored_and_its_header() {
    let (bdu, bits) = frame(PictureType::I);
    let units = [sequence(false), entry(false, Some(5)), bdu.clone()];
    let (steps, _) = run(&units).unwrap();
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no picture decoded");
    };
    let mut stored = vec![0, 0, 1];
    stored.extend(&bdu);
    assert_eq!(job.bitstream, stored);
    assert_eq!(job.header.kind, PictureType::I);
    assert_eq!(job.header.planes.acpred, Some(Plane::Raw));
    assert_eq!(job.entry.range_map_y, Some(5));
    assert_eq!(job.format.codec, Codec::Vc1);
    assert_eq!((job.format.profile_idc, job.format.level_idc), (3, 2));
    assert_eq!(job.format.coded_extent, [64, 32]);
    assert_eq!(job.format.crop, [0, 0, 64, 32]);
    let s = job.slices[0];
    assert_eq!((s.start, s.offset, s.row), (0, 4, 0));
    assert_eq!(s.size as usize, bdu.len() - 1);
    assert_eq!(s.header_bits, bits);
    assert_eq!(s.stored_header_bits, bits);
}

#[test]
fn a_skipped_picture_puts_its_anchor_out_again() {
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::I).0,
        frame(PictureType::Skipped).0,
        frame(PictureType::P).0,
    ];
    let (steps, _) = run(&units).unwrap();
    assert_eq!(
        did(&steps),
        [
            Did::Decode(0, None, None),
            Did::Output(0, 0, Some(2)),
            Did::Output(0, 1, Some(3)),
            Did::Decode(1, Some(0), None),
            Did::Output(1, 2, Some(4)),
        ]
    );
}

#[test]
fn skips_pictures_without_their_anchors() {
    // P and B before the first I, a B right after it, then a B after a broken link.
    let units = [
        sequence(false),
        entry(false, None),
        frame(PictureType::P).0,
        frame(PictureType::B).0,
        frame(PictureType::I).0,
        frame(PictureType::B).0,
        frame(PictureType::P).0,
        entry(true, None),
        frame(PictureType::I).0,
        frame(PictureType::B).0,
    ];
    let (steps, stream) = run(&units).unwrap();
    assert_eq!(stream.stats().skipped_pictures, 4);
    assert_eq!(stream.stats().pictures, 3);
    let decoded = steps
        .iter()
        .filter(|s| matches!(s, Step::Decode(_)))
        .count();
    assert_eq!(decoded, 3);
}

#[test]
fn a_frame_before_the_headers_is_skipped_and_one_without_an_entry_point_dropped() {
    let units = [
        frame(PictureType::I).0,
        sequence(false),
        frame(PictureType::I).0,
    ];
    let (steps, stream) = run(&units).unwrap();
    assert!(steps.is_empty());
    assert_eq!(stream.stats().skipped_pictures, 1);
    assert_eq!(stream.stats().dropped_pictures, 1);
}

#[test]
fn lays_out_slices_and_counts_header_bits_as_stored() {
    let (bdu, bits) = frame(PictureType::I);
    // A slice at row 1, its header 10 bits.
    let slice = unit(0x0B, &[(1, 9), (0, 1), (0, 6), (0, 16), (1, 8)], &[]);
    let units = [
        sequence(false),
        entry(false, None),
        bdu.clone(),
        slice.clone(),
    ];
    let (steps, _) = run(&units).unwrap();
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no picture decoded");
    };
    assert_eq!(job.slices.len(), 2);
    let s = job.slices[1];
    let at = 3 + bdu.len();
    assert_eq!(
        (s.start as usize, s.offset as usize, s.row),
        (at, at + 4, 1)
    );
    assert_eq!(s.size as usize, slice.len() - 1);
    assert_eq!((s.header_bits, s.stored_header_bits), (10, 10));
    assert_eq!(job.slices[0].header_bits, bits);
    assert_eq!(&job.bitstream[at..at + 4], &[0, 0, 1, 0x0B]);
}

#[test]
fn keeps_a_slice_repeating_a_row_as_the_data_of_the_one_before() {
    let (bdu, _) = frame(PictureType::I);
    let slice = unit(0x0B, &[(1, 9), (0, 1), (0, 6), (0, 16), (1, 8)], &[]);
    let units = [
        sequence(false),
        entry(false, None),
        bdu.clone(),
        slice.clone(),
        slice.clone(),
    ];
    let (steps, _) = run(&units).unwrap();
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no picture decoded");
    };
    // The second slice at row 1 isn't one: its bytes end the first's.
    assert_eq!(job.slices.len(), 2);
    assert_eq!(job.slices[1].row, 1);
    assert_eq!(job.slices[1].size as usize, 2 * slice.len() + 3 - 1);
}

#[test]
fn keeps_a_unit_of_a_suffix_no_bdu_has_inside_the_frame() {
    let (bdu, _) = frame(PictureType::I);
    let stray = vec![0x05, 0x60, 0x49];
    let units = [
        sequence(false),
        entry(false, None),
        bdu.clone(),
        stray.clone(),
    ];
    let (steps, _) = run(&units).unwrap();
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no picture decoded");
    };
    let mut stored = vec![0, 0, 1];
    stored.extend(&bdu);
    stored.extend([0, 0, 1]);
    stored.extend(&stray);
    assert_eq!(job.bitstream, stored);
    assert_eq!(job.slices.len(), 1);
    assert_eq!(job.slices[0].size as usize, stored.len() - 4);
}

#[test]
fn refuses_field_pictures() {
    let field = unit(0x0D, &[(3, 2), (0, 30)], &[]);
    let refused = run(&[sequence(true), entry(false, None), field]);
    assert!(matches!(refused, Err(DecodeError::Unsupported(_))));
}

#[test]
fn a_frame_past_the_limits_is_refused() {
    let mut stream = Stream::new(&Limits {
        max_allocation: 64,
        ..Limits::default()
    });
    let mut steps = Vec::new();
    stream.push(&sequence(false), &mut steps).unwrap();
    stream.push(&entry(false, None), &mut steps).unwrap();
    let mut big = frame(PictureType::I).0;
    big.extend([0x55; 80]);
    assert!(matches!(
        stream.push(&big, &mut steps),
        Err(DecodeError::Limit(_))
    ));
}

/// Annex L's sequence layer of a Simple profile 32x16 stream of `STRUCT_C` `struct_c`.
fn sequence_layer(struct_c: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFF, 0xFF, 0xC5, 4, 0, 0, 0];
    out.extend(struct_c);
    for word in [16u32, 32, 12, 0x8000_0000, 0, u32::MAX] {
        out.extend(word.to_le_bytes());
    }
    out
}

#[test]
fn decodes_a_simple_profile_stream_and_its_skipped_frames() {
    let layer = sequence_layer([0, 0, 0, 0]);
    // FRMCNT, PTYPE (0 I, 1 P), then the rest of each picture.
    let i = pack(&[
        (0, 2),
        (0, 1),
        (0, 7),
        (9, 5),
        (0, 1),
        (0, 1),
        (0, 1),
        (0xAB, 8),
    ]);
    let p = pack(&[
        (1, 2),
        (1, 1),
        (9, 5),
        (1, 1),
        (0, 5),
        (0, 4),
        (0, 1),
        (0, 1),
    ]);
    let units = [layer, i.clone(), vec![0x40], p];
    let (steps, _) = run(&units).unwrap();
    assert_eq!(
        did(&steps),
        [
            Did::Decode(0, None, None),
            Did::Output(0, 0, Some(1)),
            Did::Output(0, 1, Some(2)),
            Did::Decode(1, Some(0), None),
            Did::Output(1, 2, Some(3)),
        ]
    );
    let Some(Step::Decode(job)) = steps.first() else {
        panic!("no picture decoded");
    };
    assert_eq!(job.bitstream, i);
    assert_eq!(job.format.profile_idc, 0);
    assert_eq!(
        (job.format.coded_extent, job.format.crop),
        ([32, 16], [0, 0, 32, 16])
    );
    assert_eq!(job.slices[0].header_bits, 18);
    assert!(!job.format.interlaced);
}

#[test]
fn refuses_multires_pictures_at_a_smaller_size() {
    // MULTIRES, bit 14 of STRUCT_C.
    let layer = sequence_layer([0, 0x02, 0, 0]);
    let i = pack(&[(0, 2), (0, 1), (0, 7), (9, 5), (1, 2), (0, 3), (0, 8)]);
    assert!(matches!(run(&[layer, i]), Err(DecodeError::Unsupported(_))));
}

#[test]
fn range_mapping_scales_about_128_and_clips() {
    // 2x2 luma, then one Cb and Cr pair. RANGE_MAPY 7 doubles distances from 128 (16 / 8);
    // RANGE_MAPUV 0 keeps them ((9 * d + 4) >> 3 rounds back for small d).
    let mut picture = vec![128, 192, 64, 255, 130, 120];
    range_map(&mut picture, [2, 2], [Some(7), None]);
    assert_eq!(picture, [128, 255, 0, 255, 130, 120]);
    let mut picture = vec![128, 136, 120, 0, 136, 120];
    range_map(&mut picture, [2, 2], [None, Some(0)]);
    assert_eq!(picture, [128, 136, 120, 0, 137, 119]);
}
