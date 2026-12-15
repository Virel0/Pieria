//! VC-1 pictures laid out as NVDEC takes them, from jobs built by hand.

use pieria_gpu::decode::vc1::{Entry, Job, Slice};
use pieria_gpu::decode::{Codec, Format};
use pieria_headers::vc1::{Coding, FrameCoding, PictureHeader, Profile};

use super::*;

/// A B picture of 48x32 in slot 2 referring to slots 0 and 1, of two slices.
fn job() -> Job {
    let slice = |start: u32, size: u32, row: u16| Slice {
        start,
        offset: start + 4,
        size,
        header_bits: 20,
        stored_header_bits: 20,
        row,
    };
    Job {
        format: Format {
            codec: Codec::Vc1,
            profile_idc: 3,
            level_idc: 1,
            bit_depth: 8,
            coded_extent: [48, 32],
            crop: [0, 0, 48, 32],
            interlaced: false,
            slots: SLOTS,
            references: 2,
        },
        coding: Coding {
            profile: Profile::Advanced,
            size: (48, 32),
            dquant: 2,
            quantizer: 1,
            overlap: true,
            ..Coding::default()
        },
        entry: Entry {
            range_map_y: Some(3),
            ..Entry::default()
        },
        header: PictureHeader {
            fcm: FrameCoding::Progressive,
            kind: PictureType::B,
            ..PictureHeader::default()
        },
        slot: 2,
        forward: Some(0),
        backward: Some(1),
        bitstream: vec![0; 64],
        slices: vec![slice(0, 28, 0), slice(32, 28, 1)],
    }
}

#[test]
fn names_the_anchors_and_each_slices_start_code() {
    let p = picture(&job()).unwrap();
    assert_eq!((p.vc1.forward_ref_idx, p.vc1.backward_ref_idx), (0, 1));
    assert_eq!((p.vc1.frame_width, p.vc1.frame_height), (48, 32));
    assert_eq!((p.vc1.profile, p.vc1.dquant, p.vc1.quantizer), (3, 2, 1));
    assert_eq!((p.vc1.progressive_fcm, p.vc1.overlap), (1, 1));
    assert_eq!((p.vc1.intra_pic_flag, p.vc1.ref_pic_flag), (0, 0));
    assert_eq!((p.reference, p.intra), (false, false));
    assert_eq!((p.slices, p.offsets.clone()), (2, vec![0, 32]));
    assert_eq!(p.macroblocks, [3, 2]);
    // Pieria scales the pictures put out itself.
    assert_eq!((p.vc1.range_mapy_flag, p.vc1.range_mapy), (0, 0));
}

#[test]
fn an_anchor_without_references_names_none() {
    let mut j = job();
    j.header.kind = PictureType::I;
    j.forward = None;
    j.backward = None;
    let p = picture(&j).unwrap();
    assert_eq!((p.vc1.forward_ref_idx, p.vc1.backward_ref_idx), (-1, -1));
    assert_eq!((p.reference, p.intra), (true, true));
}

#[test]
fn refuses_surfaces_and_slices_it_cannot_hold() {
    let mut j = job();
    j.backward = Some(SLOTS);
    assert!(picture(&j).is_err());
    let mut j = job();
    j.forward = Some(j.slot);
    assert!(picture(&j).is_err());
    let mut j = job();
    j.slices[1].start = 64;
    assert!(picture(&j).is_err());
    let mut j = job();
    j.slices.swap(0, 1);
    assert!(picture(&j).is_err());
}
