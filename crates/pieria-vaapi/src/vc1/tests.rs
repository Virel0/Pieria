//! VC-1 pictures laid out as VA-API takes them, from jobs built by hand.

use pieria_gpu::decode::vc1::{Entry, Job, Slice};
use pieria_gpu::decode::{Codec, Format};
use pieria_headers::vc1::{Coding, FrameCoding, PictureHeader, PictureType, Plane, Profile};

use super::*;

const SURFACES: [u32; 3] = [100, 101, 102];

/// A job of a 32x16 picture (two macroblocks) of `kind` in slot 2, its data 40 bytes after a
/// four-byte start code.
fn job(kind: PictureType) -> Job {
    let coding = Coding {
        profile: Profile::Advanced,
        size: (32, 16),
        interlace: true,
        pulldown: true,
        loop_filter: true,
        extended_mv: true,
        dquant: 1,
        vstransform: true,
        quantizer: 3,
        ..Coding::default()
    };
    Job {
        format: Format {
            codec: Codec::Vc1,
            profile_idc: 3,
            level_idc: 2,
            bit_depth: 8,
            coded_extent: [32, 16],
            crop: [0, 0, 32, 16],
            interlaced: true,
            slots: 3,
            references: 2,
        },
        coding,
        entry: Entry {
            closed_entry: true,
            ..Entry::default()
        },
        header: PictureHeader {
            fcm: FrameCoding::FrameInterlace,
            kind,
            tff: true,
            pquant: 9,
            uniform: true,
            mvtab: 5,
            cbptab: 6,
            ..PictureHeader::default()
        },
        slot: 2,
        forward: None,
        backward: None,
        bitstream: vec![0; 44],
        slices: vec![Slice {
            start: 0,
            offset: 4,
            size: 40,
            header_bits: 70,
            stored_header_bits: 78,
            row: 0,
        }],
    }
}

#[test]
fn packs_the_sequence_and_picture_fields_from_the_lowest_bit() {
    let mut j = job(PictureType::B);
    j.forward = Some(0);
    j.backward = Some(1);
    j.header.bfraction = 4;
    let b = buffers(&j, &SURFACES).unwrap();
    let p = &b.picture;
    assert_eq!(
        (p.forward_reference_picture, p.backward_reference_picture),
        (100, 101)
    );
    assert_eq!(p.inloop_decoded_picture, INVALID_ID);
    // pulldown, interlace; profile 3 in bits 12 and 13.
    assert_eq!(p.sequence_fields, 0b11 | (3 << 12));
    assert_eq!((p.coded_width, p.coded_height), (32, 16));
    // closed_entry and loopfilter.
    assert_eq!(p.entrypoint_fields, 0b1010);
    // B (2), frame interlace (1 in bits 3 to 5), top field first, first field.
    assert_eq!(p.picture_fields, 2 | (1 << 3) | (1 << 6) | (1 << 7));
    // mv_table 5 in bits 6 to 8, extended_mv_flag in bit 14.
    assert_eq!(p.mv_fields, (5 << 6) | (1 << 14));
    // dquant 1, quantizer 3, PQUANT 9 in bits 5 to 9, uniform in bit 10.
    assert_eq!(p.pic_quantizer_fields, 1 | (3 << 2) | (9 << 5) | (1 << 10));
    assert_eq!(
        (p.b_picture_fraction, p.cbp_table, p.transform_fields),
        (4, 6, 1)
    );
    assert_eq!(p.range_mapping_fields, 0, "range mapping is Pieria's to do");
}

#[test]
fn hands_on_inter_bitplanes_as_decoded_and_intra_ones_complemented() {
    let mut j = job(PictureType::P);
    j.forward = Some(1);
    j.header.planes.mvtypemb = Some(Plane::Raw);
    j.header.planes.skipmb = Some(Plane::Bits(vec![1, 0]));
    let b = buffers(&j, &SURFACES).unwrap();
    assert_eq!(b.picture.raw_coding, 0b001, "MVTYPEMB raw");
    assert_eq!(b.picture.bitplane_present, 0b100, "SKIPMB coded");
    // SKIPMB is bit 1 of each nibble, the first macroblock in the low nibble.
    assert_eq!(b.bitplanes, Some(vec![0b0000_0010]));

    let mut j = job(PictureType::I);
    j.header.planes.fieldtx = Some(Plane::Bits(vec![1, 0]));
    j.header.planes.acpred = Some(Plane::Bits(vec![1, 1]));
    let b = buffers(&j, &SURFACES).unwrap();
    assert_eq!(b.picture.bitplane_present, (1 << 3) | (1 << 5));
    // Complemented: FIELDTX (bit 0) set for the second macroblock only, ACPRED (bit 1) for
    // neither.
    assert_eq!(b.bitplanes, Some(vec![0b0001_0000]));
    assert_eq!(
        (b.picture.forward_reference_picture, b.picture.raw_coding),
        (INVALID_ID, 0)
    );
}

#[test]
fn takes_the_slice_after_its_start_code_with_its_header_bits_unescaped() {
    let b = buffers(&job(PictureType::I), &SURFACES).unwrap();
    let s = b.slices[0];
    assert_eq!((s.slice_data_offset, s.slice_data_size), (4, 40));
    assert_eq!((s.macroblock_offset, s.slice_vertical_position), (70, 0));
    assert!(b.bitplanes.is_none());
}

#[test]
fn refuses_slots_and_slices_outside_the_session_and_the_data() {
    let mut j = job(PictureType::P);
    j.forward = Some(3);
    assert!(buffers(&j, &SURFACES).is_err());
    let mut j = job(PictureType::I);
    j.slices[0].size = 41;
    assert!(buffers(&j, &SURFACES).is_err());
    let mut j = job(PictureType::I);
    j.slices[0].header_bits = 40 * 8 + 1;
    assert!(buffers(&j, &SURFACES).is_err());
    let mut j = job(PictureType::I);
    j.slices.clear();
    assert!(buffers(&j, &SURFACES).is_err());
}
