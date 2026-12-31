//! The macroblock layer of interlaced frame P and B pictures (tables 91 and 92).

use pieria_headers::vc1::PictureType;

use super::layers::Pic;
use super::macroblocks::{State, inter_blocks, intra_blocks, mquant};
use super::{Rng, Writer};
use crate::tables::{cbp, modes, mv_one};

/// A motion vector differential of an interlaced frame picture (figure 113), at random.
fn frame_mv(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) {
    let (codes, lens): (&[u32], &[u8]) = match p.mvtab {
        0 => (&mv_one::MV_ONE_REF0_CODES, &mv_one::MV_ONE_REF0_LENS),
        1 => (&mv_one::MV_ONE_REF1_CODES, &mv_one::MV_ONE_REF1_LENS),
        2 => (&mv_one::MV_ONE_REF2_CODES, &mv_one::MV_ONE_REF2_LENS),
        _ => (&mv_one::MV_ONE_REF3_CODES, &mv_one::MV_ONE_REF3_LENS),
    };
    // Mostly short differences; the escape now and then.
    let index = if rng.one_in(30) {
        71
    } else {
        rng.below(40) as usize
    };
    w.symbol(codes, lens, index);
    if index == 71 {
        const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
        let (kx, ky) = K[usize::from(p.mvrange)];
        w.put(rng.next() & ((1 << kx) - 1), kx);
        w.put(rng.next() & ((1 << ky) - 1), ky);
        return;
    }
    for size in [(index as u32 + 1) % 9, (index as u32 + 1) / 9] {
        w.put(rng.next() & ((1u32 << size) - 1), size);
    }
}

/// `CBPCY` of an interlaced P or B picture.
pub(super) fn interlace_cbp(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) -> u32 {
    let cbp = 1 + rng.below(63);
    let (codes, lens): (&[u32], &[u8]) = match p.cbptab {
        0 => (&cbp::CBPCY_INTERLACE0_CODES, &cbp::CBPCY_INTERLACE0_LENS),
        1 => (&cbp::CBPCY_INTERLACE1_CODES, &cbp::CBPCY_INTERLACE1_LENS),
        2 => (&cbp::CBPCY_INTERLACE2_CODES, &cbp::CBPCY_INTERLACE2_LENS),
        3 => (&cbp::CBPCY_INTERLACE3_CODES, &cbp::CBPCY_INTERLACE3_LENS),
        4 => (&cbp::CBPCY_INTERLACE4_CODES, &cbp::CBPCY_INTERLACE4_LENS),
        5 => (&cbp::CBPCY_INTERLACE5_CODES, &cbp::CBPCY_INTERLACE5_LENS),
        6 => (&cbp::CBPCY_INTERLACE6_CODES, &cbp::CBPCY_INTERLACE6_LENS),
        _ => (&cbp::CBPCY_INTERLACE7_CODES, &cbp::CBPCY_INTERLACE7_LENS),
    };
    w.symbol(codes, lens, cbp as usize - 1);
    cbp
}

/// `MBMODE`: a row of the picture's table at random, which it returns with what the row
/// says: how many vectors (0 intra, 1, 2 fields or 4), whether a 1-MV macroblock codes its
/// differential, and whether `CBPCY` follows.
fn frame_mode(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) -> (usize, bool, bool) {
    let four = p.four_mv_switch && p.kind == PictureType::P;
    let rows = if four { 15 } else { 9 };
    let row = rng.below(rows) as usize;
    let tab = usize::from(p.mbmodetab);
    let (codes, lens): (&[u32], &[u8]) = match (four, tab) {
        (true, 0) => (
            &modes::FRAME_MODE_FOUR0_CODES,
            &modes::FRAME_MODE_FOUR0_LENS,
        ),
        (true, 1) => (
            &modes::FRAME_MODE_FOUR1_CODES,
            &modes::FRAME_MODE_FOUR1_LENS,
        ),
        (true, 2) => (
            &modes::FRAME_MODE_FOUR2_CODES,
            &modes::FRAME_MODE_FOUR2_LENS,
        ),
        (true, _) => (
            &modes::FRAME_MODE_FOUR3_CODES,
            &modes::FRAME_MODE_FOUR3_LENS,
        ),
        (false, 0) => (&modes::FRAME_MODE0_CODES, &modes::FRAME_MODE0_LENS),
        (false, 1) => (&modes::FRAME_MODE1_CODES, &modes::FRAME_MODE1_LENS),
        (false, 2) => (&modes::FRAME_MODE2_CODES, &modes::FRAME_MODE2_LENS),
        (false, _) => (&modes::FRAME_MODE3_CODES, &modes::FRAME_MODE3_LENS),
    };
    w.symbol(codes, lens, row);
    match row {
        0..=2 => (1, true, row != 2),
        3 | 4 => (1, false, true),
        5..=7 => (2, false, row != 7),
        _ if row == rows as usize - 1 => (0, false, false),
        _ => (4, false, (row - 5) % 3 != 2),
    }
}

/// An intra macroblock of an interlaced frame P or B picture, after its mode.
fn frame_intra(w: &mut Writer, p: &Pic<'_>, s: &mut State, rng: &mut Rng) {
    w.bit(rng.one_in(2)); // FIELDTX
    let present = rng.one_in(2);
    w.bit(present); // CBPPRESENT
    let cbp = if present { interlace_cbp(w, p, rng) } else { 0 };
    w.bit(rng.one_in(2)); // ACPRED
    let q = mquant(w, p, rng);
    intra_blocks(w, p, s, cbp, q, rng);
}

/// What ends an interlaced frame picture's inter macroblock: `MQDIFF`, `TTMB` and the blocks.
pub(super) fn frame_residual(w: &mut Writer, p: &Pic<'_>, s: &mut State, cbp: u32, rng: &mut Rng) {
    if cbp != 0 {
        mquant(w, p, rng);
        inter_blocks(w, p, s, cbp, rng);
    }
}

/// A block pattern of `bits` bits from the table `tab` of its kind, with the vectors it says
/// are coded.
fn block_pattern(w: &mut Writer, bits: u32, tab: u8, p: &Pic<'_>, rng: &mut Rng) {
    let pattern = rng.below(1 << bits) as usize;
    let (codes, lens): (&[u32], &[u8]) = match (bits, tab) {
        (2, 0) => (&modes::TWO_MV_BP0_CODES, &modes::TWO_MV_BP0_LENS),
        (2, 1) => (&modes::TWO_MV_BP1_CODES, &modes::TWO_MV_BP1_LENS),
        (2, 2) => (&modes::TWO_MV_BP2_CODES, &modes::TWO_MV_BP2_LENS),
        (2, _) => (&modes::TWO_MV_BP3_CODES, &modes::TWO_MV_BP3_LENS),
        (_, 0) => (&modes::FOUR_MV_BP0_CODES, &modes::FOUR_MV_BP0_LENS),
        (_, 1) => (&modes::FOUR_MV_BP1_CODES, &modes::FOUR_MV_BP1_LENS),
        (_, 2) => (&modes::FOUR_MV_BP2_CODES, &modes::FOUR_MV_BP2_LENS),
        (_, _) => (&modes::FOUR_MV_BP3_CODES, &modes::FOUR_MV_BP3_LENS),
    };
    w.symbol(codes, lens, pattern);
    for _ in 0..pattern.count_ones() {
        frame_mv(w, p, rng);
    }
}

/// A macroblock of an interlaced frame P picture (table 91).
pub(super) fn p_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, rng: &mut Rng) {
    let skipped = rng.one_in(4);
    w.bit(skipped); // SKIPMBBIT
    if skipped {
        return;
    }
    let (vectors, present, coded) = frame_mode(w, p, rng);
    if vectors == 0 {
        return frame_intra(w, p, s, rng);
    }
    let cbp = if coded { interlace_cbp(w, p, rng) } else { 0 };
    match vectors {
        1 if present => frame_mv(w, p, rng),
        1 => {}
        2 => block_pattern(w, 2, p.two_mv_bp_tab, p, rng),
        _ => block_pattern(w, 4, p.four_mv_bp_tab, p, rng),
    }
    frame_residual(w, p, s, cbp, rng);
}

/// A macroblock of an interlaced frame B picture (table 92).
pub(super) fn b_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, rng: &mut Rng) {
    let skipped = rng.one_in(4);
    w.bit(skipped); // SKIPMBBIT
    let (vectors, present, coded) = if skipped {
        (1, false, false)
    } else {
        frame_mode(w, p, rng)
    };
    if vectors == 0 {
        return frame_intra(w, p, s, rng);
    }
    let direct = rng.one_in(4);
    w.bit(direct); // DIRECTBBIT
    let mut interpolated = false;
    if !direct {
        let kind = rng.below(3);
        w.code(["0", "10", "11"][kind as usize]); // BMVTYPE
        interpolated = kind == 2;
        if vectors == 2 && !interpolated {
            w.bit(rng.one_in(2)); // MVSW
        }
    }
    if skipped {
        return;
    }
    let cbp = if coded { interlace_cbp(w, p, rng) } else { 0 };
    if !direct {
        match (vectors, interpolated) {
            (2, false) | (1, true) => block_pattern(w, 2, p.two_mv_bp_tab, p, rng),
            (2, true) => block_pattern(w, 4, p.four_mv_bp_tab, p, rng),
            _ if present => frame_mv(w, p, rng),
            _ => {}
        }
    }
    frame_residual(w, p, s, cbp, rng);
}
