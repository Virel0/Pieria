//! Made-up slices read back by the slice decoder: every kind, structure and coding flag they
//! depend on, with the longest rows and the highest.

use super::*;
use crate::bits::Bits;
use crate::frame::{Out, Params, Planes, Refs, RowInfo};
use crate::headers::{ChromaFormat, Matrices};
use crate::macroblock::Ctx;
use crate::tables::TABLES;
use pieria_core::Limits;

/// Planes 16 macroblocks by 4, each sample its place's.
fn textured(start: usize) -> Planes {
    let mut p = Planes::new(256, 64, ChromaFormat::Yuv420, &Limits::default()).unwrap();
    for plane in &mut p.data {
        for (i, s) in plane.iter_mut().enumerate() {
            *s = (i * 31 / 7 + start) as u8;
        }
    }
    p
}

#[test]
fn made_up_slices_show_what_they_say() {
    let references = [textured(1), textured(99)];
    for structure in [Structure::Frame, Structure::Top, Structure::Bottom] {
        for flags in 0..8 {
            let mut coding = Coding::concealing(structure);
            coding.f_code = [[1; 2]; 2];
            coding.frame_pred_frame_dct = flags & 1 == 1 && structure == Structure::Frame;
            coding.concealment_motion_vectors = flags & 2 == 2;
            coding.intra_vlc_format = flags & 4 == 4;
            coding.intra_dc_precision = flags % 4;
            for (kind, shows) in [
                (PictureType::I, Shows::Grey),
                (PictureType::P, Shows::Grey),
                (PictureType::P, Shows::Forward),
                (PictureType::B, Shows::Grey),
                (PictureType::B, Shows::Forward),
                (PictureType::B, Shows::Backward),
            ] {
                check((kind, coding), shows, &references);
            }
        }
    }
}

fn check((kind, coding): (PictureType, Coding), shows: Shows, references: &[Planes; 2]) {
    let params = Params {
        kind,
        coding,
        chroma: ChromaFormat::Yuv420,
        matrices: Matrices::default(),
        mb_width: 16,
        mb_rows: 2,
        second_field: false,
        extended_rows: false,
        mpeg1: None,
    };
    let mut planes = textured(50);
    let mut want = planes.clone();
    let from = match shows {
        Shows::Forward => Some(&references[0]),
        Shows::Backward => Some(&references[1]),
        Shows::Grey => None,
    };
    let mut info = RowInfo::default();
    info.reset(16);
    crate::conceal::conceal(&params, &mut want, &[RowInfo::default(), done(16)], from);
    let (bytes, header) = slice((kind, &coding), (0, 16), shows, false);
    let mut bits = Bits::new(&bytes);
    crate::slice::header(&mut bits, false).unwrap();
    assert_eq!(bits.position(), header as usize);
    let ctx = Ctx {
        p: &params,
        refs: Refs {
            forward: Some(&references[0]),
            backward: Some(&references[1]),
            own: None,
        },
        t: &TABLES,
    };
    let mut out: Out<'_> = params.row_out(&mut planes, 0);
    crate::slice::row(&ctx, [bytes.as_slice()].into_iter(), 0, &mut out, &mut info);
    assert_eq!(info.errors, 0, "{kind:?} {coding:?} {shows:?}");
    assert!(info.decoded.iter().all(|&d| d));
    assert!(planes.data == want.data, "{kind:?} {coding:?} {shows:?}");
}

/// A row whose macroblocks were all decoded.
fn done(width: usize) -> RowInfo {
    let mut info = RowInfo::default();
    info.reset(width);
    info.decoded.fill(true);
    info
}

#[test]
fn a_row_past_the_128th_says_so_in_its_header() {
    let coding = Coding::concealing(Structure::Frame);
    let (bytes, header) = slice((PictureType::P, &coding), (300, 2), Shows::Forward, true);
    assert_eq!(header, 9);
    assert_eq!(bytes[0] >> 5, 2);
}
