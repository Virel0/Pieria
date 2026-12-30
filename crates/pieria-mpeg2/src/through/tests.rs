//! Slices written by hand, code by code from Annex B, read through: where each one stops.

use super::*;
use crate::frame::{Params, Refs};
use crate::headers::{ChromaFormat, Coding, Matrices, Structure};
use crate::synth::Writer;
use crate::tables::TABLES;

/// A picture of 4 by 2 macroblocks.
fn params(kind: PictureType, structure: Structure) -> Params {
    let mut coding = Coding::concealing(structure);
    coding.f_code = [[1; 2]; 2];
    coding.frame_pred_frame_dct = structure == Structure::Frame;
    Params {
        kind,
        coding,
        chroma: ChromaFormat::Yuv420,
        matrices: Matrices::default(),
        mb_width: 4,
        mb_rows: 2,
        second_field: false,
        extended_rows: false,
        mpeg1: None,
    }
}

/// Reads the slice of row `row` of `codes`, after quantiser_scale_code 1 and no extra bits, padded with
/// zeros: the column it reached, how many of the codes' bits it took, and whether it was whole.
fn read(p: &Params, row: usize, codes: &[&str]) -> (usize, usize, bool) {
    let mut w = Writer::default();
    w.code("00001 0");
    for code in codes {
        w.code(code);
    }
    let mut data = w.data;
    data.extend([0; 3]);
    let ctx = Ctx {
        p,
        refs: Refs::default(),
        t: &TABLES,
    };
    let got = through(&ctx, &data, row, false);
    (got.until, got.bits.saturating_sub(6), got.whole)
}

/// An intra macroblock of a P-picture right after the one before, its six blocks a DC size of 0 and End
/// of block: 1 + 5 + 4 * (3 + 2) + 2 * (2 + 2) = 34 bits.
const GREY: &str = "1 00011 10010 10010 10010 10010 0010 0010";

#[test]
fn a_slice_ends_where_its_zeros_start() {
    let p = params(PictureType::P, Structure::Frame);
    assert_eq!(read(&p, 0, &[GREY]), (1, 34, true));
    assert_eq!(read(&p, 0, &[GREY, GREY]), (2, 68, true));
    // One that starts at the third column, and two skipped between two.
    assert_eq!(read(&p, 0, &["010", &GREY[2..]]), (3, 36, true));
    assert_eq!(read(&p, 0, &[GREY, "010", &GREY[2..]]), (4, 70, true));
}

#[test]
fn what_follows_the_last_whole_macroblock_is_damage() {
    let p = params(PictureType::P, Structure::Frame);
    // A macroblock past the right edge, a type and a coefficient no table has, and an end in a block.
    let past = [GREY, GREY, GREY, GREY, GREY];
    assert_eq!(read(&p, 0, &past), (4, 136, false));
    assert_eq!(read(&p, 0, &[GREY, "1 000000 1"]), (1, 34, false));
    assert_eq!(
        read(&p, 0, &[GREY, "1 00011 100 0000 0000 0000 1"]),
        (1, 34, false)
    );
    assert_eq!(read(&p, 0, &["000000 1"]), (0, 0, false));
}

#[test]
fn a_block_of_more_than_64_coefficients_is_damage() {
    let p = params(PictureType::P, Structure::Frame);
    // After the DC term, an escape of run 62 and level 1 is the last place, and one of 63 is past it.
    let escape = |run: &str, level: &str| {
        let first = format!("1 00011 100 000001 {run} {level} 10");
        read(&p, 0, &[&first, "10010 10010 10010 0010 0010"])
    };
    assert_eq!(escape("111110", "000000000001"), (1, 58, true));
    assert_eq!(escape("111111", "000000000001").0, 0);
    // Levels of 0 and -2048 (Table B.16).
    assert_eq!(escape("000000", "000000000000").0, 0);
    assert_eq!(escape("000000", "100000000000").0, 0);
}

/// A macroblock of a P-picture right after the one before, predicted forward with nothing added, its
/// vector's components those codes.
fn moved(by: [&str; 2]) -> String {
    format!("1 001 {} {}", by[0], by[1])
}

#[test]
fn a_vector_out_of_the_reference_picture_is_damage() {
    let p = params(PictureType::P, Structure::Frame);
    // motion_code 0, and half a sample left, right, up and down (Table B.10).
    let (still, less, more) = ("1", "011", "010");
    let reached = |row, first: [&str; 2]| read(&p, row, &[&moved(first)]).0;
    // At the top left: right and down stay inside.
    assert_eq!(reached(0, [still, still]), 1);
    assert_eq!(reached(0, [more, more]), 1);
    assert_eq!(reached(0, [less, still]), 0);
    assert_eq!(reached(0, [still, less]), 0);
    // At the bottom left, up stays inside.
    assert_eq!(reached(1, [still, less]), 1);
    assert_eq!(reached(1, [still, more]), 0);
    // At the right edge, whose macroblock starts the slice: an increment of 4.
    let last = |by: &str| read(&p, 0, &[&format!("0011 001 {by} 1")]).0;
    assert_eq!([last(less), last(still), last(more)], [4, 4, 0]);
}

#[test]
fn a_skipped_macroblock_that_moves_out_is_damage() {
    let p = params(PictureType::B, Structure::Frame);
    // Forward, half a sample right; then the next macroblock not moved, or two skipped, which move as
    // the first did, and the last not moved: all inside.
    let first = |by: &str| format!("1 0010 {by}");
    let unmoved = "0010 011 1";
    assert_eq!(read(&p, 0, &[&first("010 1"), "1", unmoved]).0, 2);
    assert_eq!(read(&p, 0, &[&first("010 1"), "010", unmoved]).0, 4);
    // With an f_code of 3, a motion_code of 9 and a residual of 3 are 36 half samples right (7.6.3.1):
    // the third column's 16 samples from there on end past the edge.
    let mut wide = p.clone();
    wide.coding.f_code = [[3; 2]; 2];
    let far = "0000 0101 00 11 1";
    assert_eq!(read(&wide, 0, &[&first(far), "010", unmoved]).0, 1);
}

#[test]
fn a_field_alone_refers_only_to_the_first() {
    let mut p = params(PictureType::P, Structure::Bottom);
    p.second_field = true;
    let ctx = Ctx {
        p: &p,
        refs: Refs::default(),
        t: &TABLES,
    };
    let reached = |macroblock: &str, alone| {
        let mut w = Writer::default();
        w.code("00001 0 1");
        w.code(macroblock);
        let mut data = w.data;
        data.extend([0; 3]);
        through(&ctx, &data, 0, alone).until
    };
    // Field prediction from the top field, and from the bottom, a field of the frame before.
    let (top, bottom) = ("001 01 0 1 1", "001 01 1 1 1");
    assert_eq!([reached(top, true), reached(bottom, true)], [1, 0]);
    assert_eq!([reached(top, false), reached(bottom, false)], [1, 1]);
    // Dual-prime takes both, and 16 x 8 one for each half.
    let dual = "001 11 1 0 1 0";
    assert_eq!([reached(dual, true), reached(dual, false)], [0, 1]);
    let halves = |r: &str| reached(&format!("001 10 0 1 1 {r} 1 1"), true);
    assert_eq!([halves("0"), halves("1")], [1, 0]);
    assert!(alone(PictureType::P, true, false));
    assert!(!alone(PictureType::P, true, true));
    assert!(!alone(PictureType::I, true, false));
}
