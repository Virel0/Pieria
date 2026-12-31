//! The macroblock layer (clauses 7.1.3 and 9.1.3) of each kind of picture.

use std::ops::Range;

use pieria_headers::vc1::{FrameCoding, PictureType};

use super::blocks::{self, Escape};
use super::layers::{MvMode, Pic};
use super::{Config, Rng, Writer};
use crate::tables::{cbp, mv};

/// What the macroblock layer carries from one macroblock to the next.
#[derive(Debug)]
pub(super) struct State {
    mb_w: usize,
    /// Whether each luma block of an I picture is coded, which predicts `CBPCY`.
    coded: Vec<u8>,
    slice_top: usize,
    escape: Escape,
}

impl State {
    pub(super) fn new(c: &Config) -> Self {
        let (w, h) = c.macroblocks();
        Self {
            mb_w: w,
            coded: vec![0; w * h * 4],
            slice_top: 0,
            escape: Escape::default(),
        }
    }

    /// Starts a slice at macroblock row `row`.
    pub(super) fn new_slice(&mut self, row: usize) {
        self.slice_top = row;
        self.escape = Escape::default();
    }

    /// The code value that gives an I picture's macroblock the pattern `cbp` (figure 34).
    fn cbp_code(&mut self, mbx: usize, mby: usize, cbp: u32) -> u32 {
        let w = self.mb_w * 2;
        let top = self.slice_top * 2;
        let mut code = cbp & 3;
        for blk in 0..4 {
            let (bx, by) = (mbx * 2 + (blk & 1), mby * 2 + (blk >> 1));
            let get = |x: isize, y: isize| -> u8 {
                if x < 0 || y < top as isize {
                    0
                } else {
                    self.coded[y as usize * w + x as usize]
                }
            };
            let (x, y) = (bx as isize, by as isize);
            let (lt, t, l) = (get(x - 1, y - 1), get(x, y - 1), get(x - 1, y));
            let predicted = if lt == t { l } else { t };
            let bit = (cbp >> (5 - blk) & 1) as u8;
            self.coded[by * w + bx] = bit;
            code |= u32::from(bit ^ predicted) << (5 - blk);
        }
        code
    }
}

/// Writes the macroblocks of rows `rows`.
pub(super) fn rows(w: &mut Writer, p: &Pic<'_>, s: &mut State, rows: Range<usize>, rng: &mut Rng) {
    let (mb_w, _) = p.c.macroblocks();
    for mby in rows {
        for mbx in 0..mb_w {
            match (p.fcm, p.kind) {
                (_, PictureType::I | PictureType::Bi) => intra_mb(w, p, s, (mbx, mby), rng),
                (FrameCoding::FieldInterlace, PictureType::P) => {
                    super::field::p_mb(w, p, s, (mbx, mby), rng);
                }
                (FrameCoding::FieldInterlace, _) => super::field::b_mb(w, p, s, rng),
                (FrameCoding::Progressive, PictureType::P) => p_mb(w, p, s, (mbx, mby), rng),
                (FrameCoding::Progressive, _) => b_mb(w, p, s, rng),
                (_, PictureType::P) => super::frame::p_mb(w, p, s, rng),
                _ => super::frame::b_mb(w, p, s, rng),
            }
        }
    }
}

/// `MQDIFF`, where macroblocks carry their quantizer; gives the quantizer in force as far as
/// the block layer's syntax follows it: 1, 2, or anything else.
pub(super) fn mquant(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) -> u8 {
    match p.mquant {
        Some(true) => {
            w.bit(rng.one_in(2));
            // `ALTPQUANT` is above `PQUANT`: either way the quantizer is 3 or more unless
            // the picture's is below.
            p.pquant.max(3)
        }
        Some(false) => {
            let most = 31u32.saturating_sub(u32::from(p.pquant)).min(6);
            let diff = rng.below(most + 1);
            w.put(diff, 3);
            p.pquant + diff as u8
        }
        None => p.pquant,
    }
}

/// The six blocks of an intra macroblock.
pub(super) fn intra_blocks(
    w: &mut Writer,
    p: &Pic<'_>,
    s: &mut State,
    cbp: u32,
    q: u8,
    rng: &mut Rng,
) {
    let intra_picture = matches!(p.kind, PictureType::I | PictureType::Bi);
    for blk in 0..6 {
        let coded = cbp >> (5 - blk) & 1 == 1;
        blocks::intra(w, p, &mut s.escape, (blk < 4, coded, q, intra_picture), rng);
    }
}

/// A macroblock of an I or BI picture (tables 27, 28 and 90).
fn intra_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, (mbx, mby): (usize, usize), rng: &mut Rng) {
    if p.fcm == FrameCoding::FrameInterlace {
        w.bit(rng.one_in(2)); // FIELDTX
    }
    let cbp = rng.below(64);
    let code = s.cbp_code(mbx, mby, cbp);
    w.symbol(&cbp::CBPCY_I_CODES, &cbp::CBPCY_I_LENS, code as usize);
    w.bit(rng.one_in(2)); // ACPRED
    if p.condover == 3 {
        w.bit(rng.one_in(2)); // OVERFLAGMB
    }
    let q = if p.c.advanced() {
        mquant(w, p, rng)
    } else {
        p.pquant
    };
    // Where the quantizer may be `ALTPQUANT` on an edge, the DC's extra bits follow the
    // picture's only if it can't be 1 or 2 either way.
    intra_blocks(w, p, s, cbp, q, rng);
}

/// `CBPCY` of a progressive P or B picture: a pattern that isn't empty.
fn progressive_cbp(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) -> u32 {
    let cbp = 1 + rng.below(63);
    let (codes, lens): (&[u32], &[u8]) = match p.cbptab {
        0 => (&cbp::CBPCY_P0_CODES, &cbp::CBPCY_P0_LENS),
        1 => (&cbp::CBPCY_P1_CODES, &cbp::CBPCY_P1_LENS),
        2 => (&cbp::CBPCY_P2_CODES, &cbp::CBPCY_P2_LENS),
        _ => (&cbp::CBPCY_P3_CODES, &cbp::CBPCY_P3_LENS),
    };
    w.symbol(codes, lens, cbp as usize);
    cbp
}

/// A progressive motion vector's code: the inner index `k` (0 no difference, 36 intra) and
/// the `more_present` flag (figure 50).
fn mv_code(w: &mut Writer, p: &Pic<'_>, k: usize, more: bool) {
    let (codes, lens): (&[u32], &[u8]) = match p.mvtab {
        0 => (&mv::MV_DIFF0_CODES, &mv::MV_DIFF0_LENS),
        1 => (&mv::MV_DIFF1_CODES, &mv::MV_DIFF1_LENS),
        2 => (&mv::MV_DIFF2_CODES, &mv::MV_DIFF2_LENS),
        _ => (&mv::MV_DIFF3_CODES, &mv::MV_DIFF3_LENS),
    };
    w.symbol(codes, lens, k + 37 * usize::from(more) - 1);
}

/// The bits after a progressive motion vector's code for inner index `k`, at random.
fn mv_bits(w: &mut Writer, p: &Pic<'_>, k: usize, rng: &mut Rng) {
    const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
    const SIZE: [u32; 6] = [0, 2, 3, 4, 5, 8];
    let half = u32::from(matches!(
        p.mv_mode,
        MvMode::HalfPel | MvMode::HalfPelBilinear
    ));
    match k {
        0 | 36 => {}
        35 => {
            let (kx, ky) = K[usize::from(p.mvrange)];
            w.put(rng.next() & ((1 << (kx - half)) - 1), kx - half);
            w.put(rng.next() & ((1 << (ky - half)) - 1), ky - half);
        }
        _ => {
            for i in [k % 6, k / 6] {
                let size = SIZE[i].saturating_sub(u32::from(half == 1 && i == 5));
                w.put(rng.next() & ((1u32 << size) - 1), size);
            }
        }
    }
}

/// The blocks of an inter macroblock whose coded ones are `cbp`.
pub(super) fn inter_blocks(w: &mut Writer, p: &Pic<'_>, s: &mut State, cbp: u32, rng: &mut Rng) {
    let mut t = blocks::ttmb(w, p, cbp != 0, rng);
    for blk in 0..6 {
        if cbp >> (5 - blk) & 1 == 1 {
            blocks::inter(w, p, &mut t, &mut s.escape, rng);
        }
    }
}

/// An intra macroblock of a progressive P or B picture, after its motion vector code.
fn progressive_intra(w: &mut Writer, p: &Pic<'_>, s: &mut State, more: bool, rng: &mut Rng) {
    let (mut q, mut cbp) = (p.pquant, 0);
    if more {
        w.bit(rng.one_in(2)); // ACPRED
        cbp = progressive_cbp(w, p, rng);
        q = mquant(w, p, rng);
    } else {
        q = q.max(mquant(w, p, rng));
        w.bit(rng.one_in(2)); // ACPRED
    }
    intra_blocks(w, p, s, cbp, q, rng);
}

/// A macroblock of a progressive P picture (table 29). Only the picture's first macroblock
/// codes a vector, a small one that the others' predictors repeat, so that no predictor lies
/// far enough from its neighbours for `HYBRIDPRED` to be coded.
fn p_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, at: (usize, usize), rng: &mut Rng) {
    let first = at == (0, 0);
    let four = p.mv_mode == MvMode::Mixed && !first && rng.one_in(3);
    if p.mv_mode == MvMode::Mixed {
        w.bit(four); // MVMODEBIT
    }
    let skipped = !first && rng.one_in(4);
    w.bit(skipped); // SKIPMBBIT
    if skipped {
        return;
    }
    if four {
        // Each luma block with its bit set codes no difference and has coefficients.
        let cbp = rng.below(64);
        w.symbol(p_cbp_codes(p).0, p_cbp_codes(p).1, cbp as usize);
        for blk in 0..4 {
            if cbp >> (5 - blk) & 1 == 1 {
                mv_code(w, p, 0, true);
            }
        }
        if cbp != 0 {
            mquant(w, p, rng);
            inter_blocks(w, p, s, cbp, rng);
        }
        return;
    }
    if first {
        // The escape: each component whole, within four samples of zero.
        let more = rng.one_in(2);
        mv_code(w, p, 35, more);
        const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];
        let (kx, ky) = K[usize::from(p.mvrange)];
        let half = matches!(p.mv_mode, MvMode::HalfPel | MvMode::HalfPelBilinear);
        for k in [kx, ky] {
            let v = rng.below(33) as i32 - 16;
            let (v, k) = if half { (v / 2, k - 1) } else { (v, k) };
            w.put(v as u32 & ((1 << k) - 1), k);
        }
        if more {
            let cbp = progressive_cbp(w, p, rng);
            mquant(w, p, rng);
            inter_blocks(w, p, s, cbp, rng);
        }
        return;
    }
    if rng.one_in(8) {
        let more = rng.one_in(2);
        mv_code(w, p, 36, more);
        progressive_intra(w, p, s, more, rng);
        return;
    }
    mv_code(w, p, 0, true);
    let cbp = progressive_cbp(w, p, rng);
    mquant(w, p, rng);
    inter_blocks(w, p, s, cbp, rng);
}

/// The `CBPCY` table of a progressive P or B picture.
fn p_cbp_codes(p: &Pic<'_>) -> (&'static [u32], &'static [u8]) {
    match p.cbptab {
        0 => (&cbp::CBPCY_P0_CODES, &cbp::CBPCY_P0_LENS),
        1 => (&cbp::CBPCY_P1_CODES, &cbp::CBPCY_P1_LENS),
        2 => (&cbp::CBPCY_P2_CODES, &cbp::CBPCY_P2_LENS),
        _ => (&cbp::CBPCY_P3_CODES, &cbp::CBPCY_P3_LENS),
    }
}

/// A macroblock of a progressive B picture (table 30).
fn b_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, rng: &mut Rng) {
    let direct = rng.one_in(4);
    let skipped = rng.one_in(4);
    w.bit(direct); // DIRECTBBIT
    w.bit(skipped); // SKIPMBBIT
    let (mut k, mut more) = (0, false);
    let mut interpolated = false;
    if !direct {
        if !skipped {
            k = match rng.below(10) {
                0 => 36,
                1 => 35,
                _ => rng.below(35) as usize,
            };
            more = k == 0 || rng.one_in(2);
            mv_code(w, p, k, more);
            mv_bits(w, p, k, rng);
        }
        if k != 36 {
            // BMVTYPE: one way, the other, or both.
            let kind = rng.below(3);
            w.code(["0", "10", "11"][kind as usize]);
            interpolated = kind == 2;
        }
    }
    if skipped {
        return;
    }
    if direct {
        let cbp = progressive_cbp(w, p, rng);
        mquant(w, p, rng);
        return inter_blocks(w, p, s, cbp, rng);
    }
    if k == 36 {
        return progressive_intra(w, p, s, more, rng);
    }
    if !more {
        return;
    }
    if interpolated {
        // BMV2, which can't say intra.
        let k = rng.below(36) as usize;
        let more = k == 0 || rng.one_in(2);
        mv_code(w, p, k, more);
        mv_bits(w, p, k, rng);
        if !more {
            return;
        }
    }
    let cbp = progressive_cbp(w, p, rng);
    mquant(w, p, rng);
    inter_blocks(w, p, s, cbp, rng);
}
