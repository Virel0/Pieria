//! Frames coded as two field pictures: the picture layer of tables 85 to 89 and the
//! macroblock layer of tables 94 and 95.
//!
//! A P field's `HYBRIDPRED` depends on the vectors around, which the writer doesn't follow,
//! so each P field is written one of two ways that never code it: calm, where only the first
//! macroblock codes a small vector and the others repeat their predictors; or chequered, where
//! every other macroblock is intra, so that no vector has both a neighbour above and one to
//! the left, and the vectors are anything. B fields have no hybrid prediction and code any.

use pieria_headers::vc1::PictureType;

use super::frame::{frame_residual, interlace_cbp};
use super::layers::{self, MvMode, Pic};
use super::macroblocks::{self, State, intra_blocks, mquant};
use super::start::unit;
use super::{Config, Rng, Writer};
use crate::tables::{field_modes as fm, modes, mv_one, mv_two};

use PictureType::{B, Bi, I, P};

/// Table 75's `k_x` and `k_y`.
const K: [(u32, u32); 4] = [(9, 8), (10, 9), (12, 10), (13, 11)];

/// The fields of table 85 before the first field's own header.
fn frame_header(w: &mut Writer, c: &Config, fptype: u32, rng: &mut Rng) {
    w.code("11"); // FCM
    w.put(fptype, 3);
    if c.pulldown {
        w.bit(c.seed & 1 == 0); // TFF
        w.bit(rng.one_in(2)); // RFF
    }
    w.bit(rng.one_in(2)); // RNDCTRL
    w.bit(false); // UVSAMP
    if fptype >= 4 {
        w.put(rng.below(7), 3); // BFRACTION
    } else if c.refdist {
        match rng.below(6) {
            n @ 0..=2 => w.put(n, 2),
            n => {
                w.code("11");
                w.ones(n - 3, 14);
            }
        }
    }
}

/// One field's own header (tables 87 to 89).
fn field_header(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    layers::quantizer(w, p, rng);
    if !matches!(p.kind, P | B) {
        return layers::intra_header(w, p, rng);
    }
    let is_p = p.kind == P;
    p.two_references = !is_p || rng.one_in(2);
    if is_p {
        w.bit(p.two_references); // NUMREF
        if !p.two_references {
            w.bit(rng.one_in(2)); // REFFIELD
        }
    }
    layers::mvrange(w, p, rng);
    if p.c.extended_dmv {
        p.dmvrange = rng.below(4) as u8;
        w.ones(u32::from(p.dmvrange), 3);
    }
    let low = [
        MvMode::HalfPelBilinear,
        MvMode::OneMv,
        MvMode::HalfPel,
        MvMode::Mixed,
    ];
    let high = [
        MvMode::OneMv,
        MvMode::Mixed,
        MvMode::HalfPel,
        MvMode::HalfPelBilinear,
    ];
    let place = rng.below(4) as usize;
    p.mv_mode = if p.pquant > 12 {
        low[place]
    } else {
        high[place]
    };
    if is_p && rng.one_in(3) {
        w.code("0001");
        w.code(["1", "01", "001", "000"][place]); // MVMODE2
        let which = rng.below(3);
        w.code(["1", "00", "01"][which as usize]); // INTCOMPFIELD
        for _ in 0..if which == 0 { 4 } else { 2 } {
            w.put(rng.below(64), 6); // LUMSCALE and LUMSHIFT
        }
    } else if is_p {
        w.code(["1", "01", "001", "0000"][place]);
    } else {
        w.code(["1", "01", "001", "000"][place]);
        layers::raw_plane(w); // FORWARDMB
    }
    p.calm = is_p && (p.mv_mode == MvMode::Mixed || rng.one_in(3));
    p.mbmodetab = rng.below(8) as u8;
    p.mvtab = rng.below(if p.two_references { 8 } else { 4 }) as u8;
    p.cbptab = rng.below(8) as u8;
    w.put(u32::from(p.mbmodetab), 3);
    w.put(u32::from(p.mvtab), if p.two_references { 3 } else { 2 });
    w.put(u32::from(p.cbptab), 3);
    if p.mv_mode == MvMode::Mixed {
        w.put(u32::from(p.four_mv_bp_tab), 2);
    }
    layers::transform(w, p, rng);
}

/// The units of a frame of `kind` coded as two fields: the frame's with its first field and
/// the second field's, each with the slices cut from it. `first` is whether the frame is the
/// stream's first.
pub(super) fn frame(c: &Config, kind: PictureType, first: bool, rng: &mut Rng) -> Vec<Vec<u8>> {
    // A stream's first frame has no frame before for a P field to predict from.
    let (fptype, kinds) = match (kind, rng.below(4)) {
        (I, n) if n == 0 || first => (0, [I, I]),
        (I, _) => (1, [I, P]),
        (P, 0) => (2, [P, I]),
        (P, _) => (3, [P, P]),
        (B, 0) => (5, [B, Bi]),
        (B, 1) => (6, [Bi, B]),
        (B, _) => (4, [B, B]),
        _ => (7, [Bi, Bi]),
    };
    let rows = (c.size.1 as usize).div_ceil(2).div_ceil(16);
    let at_frame = rng.clone();
    let mut units = Vec::new();
    for (second, kind) in kinds.into_iter().enumerate() {
        let mut w = Writer::default();
        if second == 0 {
            frame_header(&mut w, c, fptype, rng);
        }
        let at_field = rng.clone();
        let mut p = layers::new_pic(c, kind, rng);
        p.four_mv_bp_tab = rng.below(4) as u8;
        field_header(&mut w, &mut p, rng);
        let mut state = State::new(c);
        let cut = if c.slices && rows > 2 {
            1 + rng.below(rows as u32 - 1) as usize
        } else {
            rows
        };
        macroblocks::rows(&mut w, &p, &mut state, 0..cut, rng);
        w.stop();
        units.push(unit(if second == 0 { 0x0D } else { 0x0C }, &w.bytes));
        if cut == rows {
            continue;
        }
        let mut s = Writer::default();
        s.put((second * rows + cut) as u32, 9); // SLICE_ADDR
        let repeat = c.repeat_headers && rng.one_in(2);
        s.bit(repeat); // PIC_HEADER_FLAG
        if repeat {
            // The frame's fields and this field's header again, as they were written.
            frame_header(&mut s, c, fptype, &mut at_frame.clone());
            let mut again = at_field.clone();
            let mut copy = layers::new_pic(c, kind, &mut again);
            copy.four_mv_bp_tab = again.below(4) as u8;
            field_header(&mut s, &mut copy, &mut again);
        }
        state.new_slice(cut);
        macroblocks::rows(&mut s, &p, &mut state, cut..rows, rng);
        s.stop();
        units.push(unit(0x0B, &s.bytes));
    }
    units
}

/// `MBMODE` `mode` of tables 111 and 112.
fn mode(w: &mut Writer, p: &Pic<'_>, mode: usize) {
    let tab = usize::from(p.mbmodetab);
    macro_rules! tables {
        ($($c:ident $l:ident),+) => {
            [$((&fm::$c[..], &fm::$l[..])),+]
        };
    }
    let (codes, lens) = if p.mv_mode == MvMode::Mixed {
        tables!(
            FIELD_MODE_MIXED0_CODES FIELD_MODE_MIXED0_LENS,
            FIELD_MODE_MIXED1_CODES FIELD_MODE_MIXED1_LENS,
            FIELD_MODE_MIXED2_CODES FIELD_MODE_MIXED2_LENS,
            FIELD_MODE_MIXED3_CODES FIELD_MODE_MIXED3_LENS,
            FIELD_MODE_MIXED4_CODES FIELD_MODE_MIXED4_LENS,
            FIELD_MODE_MIXED5_CODES FIELD_MODE_MIXED5_LENS,
            FIELD_MODE_MIXED6_CODES FIELD_MODE_MIXED6_LENS,
            FIELD_MODE_MIXED7_CODES FIELD_MODE_MIXED7_LENS
        )[tab]
    } else {
        tables!(
            FIELD_MODE0_CODES FIELD_MODE0_LENS,
            FIELD_MODE1_CODES FIELD_MODE1_LENS,
            FIELD_MODE2_CODES FIELD_MODE2_LENS,
            FIELD_MODE3_CODES FIELD_MODE3_LENS,
            FIELD_MODE4_CODES FIELD_MODE4_LENS,
            FIELD_MODE5_CODES FIELD_MODE5_LENS,
            FIELD_MODE6_CODES FIELD_MODE6_LENS,
            FIELD_MODE7_CODES FIELD_MODE7_LENS
        )[tab]
    };
    w.symbol(codes, lens, mode);
}

/// The picture's motion vector table.
fn mv_table(p: &Pic<'_>) -> (&'static [u32], &'static [u8]) {
    macro_rules! tables {
        ($m:ident, $($c:ident $l:ident),+) => {
            [$((&$m::$c[..], &$m::$l[..])),+]
        };
    }
    if p.two_references {
        tables!(
            mv_two,
            MV_TWO_REF0_CODES MV_TWO_REF0_LENS,
            MV_TWO_REF1_CODES MV_TWO_REF1_LENS,
            MV_TWO_REF2_CODES MV_TWO_REF2_LENS,
            MV_TWO_REF3_CODES MV_TWO_REF3_LENS,
            MV_TWO_REF4_CODES MV_TWO_REF4_LENS,
            MV_TWO_REF5_CODES MV_TWO_REF5_LENS,
            MV_TWO_REF6_CODES MV_TWO_REF6_LENS,
            MV_TWO_REF7_CODES MV_TWO_REF7_LENS
        )[usize::from(p.mvtab)]
    } else {
        tables!(
            mv_one,
            MV_ONE_REF0_CODES MV_ONE_REF0_LENS,
            MV_ONE_REF1_CODES MV_ONE_REF1_LENS,
            MV_ONE_REF2_CODES MV_ONE_REF2_LENS,
            MV_ONE_REF3_CODES MV_ONE_REF3_LENS
        )[usize::from(p.mvtab)]
    }
}

/// A motion vector differential at random (figures 113 and 114).
fn field_mv(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) {
    let (codes, lens) = mv_table(p);
    let escape = codes.len() - 1;
    let index = if rng.one_in(30) {
        escape
    } else {
        rng.below(escape as u32) as usize
    };
    w.symbol(codes, lens, index);
    if index == escape {
        let (kx, ky) = K[usize::from(p.mvrange)];
        w.put(rng.next() & ((1 << kx) - 1), kx);
        w.put(rng.next() & ((1 << ky) - 1), ky);
        return;
    }
    let (wide_x, wide_y) = (u32::from(p.dmvrange & 1), u32::from(p.dmvrange >> 1));
    let across = (index as u32 + 1) % 9;
    let down = (index as u32 + 1) / 9;
    let sizes = if p.two_references {
        const SIZE: [u32; 16] = [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7];
        let y = if down > 1 {
            SIZE[(down + 2 * wide_y) as usize]
        } else {
            0
        };
        [if across == 0 { 0 } else { across + wide_x }, y]
    } else {
        [
            if across == 0 { 0 } else { across + wide_x },
            if down == 0 { 0 } else { down + wide_y },
        ]
    };
    for size in sizes {
        w.put(rng.next() & ((1u32 << size) - 1), size);
    }
}

/// A small vector as the escape codes it: each component within `most` of zero.
fn small_mv(w: &mut Writer, p: &Pic<'_>, most: u32, rng: &mut Rng) {
    let (codes, lens) = mv_table(p);
    w.symbol(codes, lens, codes.len() - 1);
    let (kx, ky) = K[usize::from(p.mvrange)];
    let x = rng.below(2 * most + 1) as i32 - most as i32;
    let y = rng.below(2 * most + 1) as i32 - most as i32;
    w.put(x as u32 & ((1 << kx) - 1), kx);
    // With two references the last bit chooses the predictor: the dominant one here.
    let y = if p.two_references { y * 2 } else { y };
    w.put(y as u32 & ((1 << ky) - 1), ky);
}

/// An intra macroblock after its mode (tables 94 and 95).
fn intra(w: &mut Writer, p: &Pic<'_>, s: &mut State, cbp: bool, rng: &mut Rng) {
    let q = mquant(w, p, rng);
    w.bit(rng.one_in(2)); // ACPRED
    let cbp = if cbp { interlace_cbp(w, p, rng) } else { 0 };
    intra_blocks(w, p, s, cbp, q, rng);
}

/// `4MVBP` `pattern`.
fn four_mv_pattern(w: &mut Writer, p: &Pic<'_>, pattern: usize) {
    let (codes, lens): (&[u32], &[u8]) = match p.four_mv_bp_tab {
        0 => (&modes::FOUR_MV_BP0_CODES, &modes::FOUR_MV_BP0_LENS),
        1 => (&modes::FOUR_MV_BP1_CODES, &modes::FOUR_MV_BP1_LENS),
        2 => (&modes::FOUR_MV_BP2_CODES, &modes::FOUR_MV_BP2_LENS),
        _ => (&modes::FOUR_MV_BP3_CODES, &modes::FOUR_MV_BP3_LENS),
    };
    w.symbol(codes, lens, pattern);
}

/// What follows an inter macroblock's vectors: `CBPCY` where `coded`, and the blocks.
fn residual(w: &mut Writer, p: &Pic<'_>, s: &mut State, coded: bool, rng: &mut Rng) {
    let cbp = if coded { interlace_cbp(w, p, rng) } else { 0 };
    frame_residual(w, p, s, cbp, rng);
}

/// A macroblock of a field P picture (table 94).
pub(super) fn p_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, at: (usize, usize), rng: &mut Rng) {
    let coded = rng.one_in(2);
    if !p.calm {
        if (at.0 + at.1) % 2 == 1 {
            mode(w, p, usize::from(coded));
            return intra(w, p, s, coded, rng);
        }
        let present = !rng.one_in(4);
        mode(w, p, 2 + usize::from(present) + 2 * usize::from(coded));
        if present {
            field_mv(w, p, rng);
        }
        return residual(w, p, s, coded, rng);
    }
    if at == (0, 0) {
        mode(w, p, 3 + 2 * usize::from(coded));
        let half = matches!(p.mv_mode, MvMode::HalfPel | MvMode::HalfPelBilinear);
        // No reference frame distance stretches a zero vector; others stay within reach.
        let most = match (p.c.refdist, half) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 3,
        };
        small_mv(w, p, most, rng);
        return residual(w, p, s, coded, rng);
    }
    match rng.below(8) {
        0 => {
            mode(w, p, usize::from(coded));
            intra(w, p, s, coded, rng);
        }
        1 | 2 if p.mv_mode == MvMode::Mixed => {
            mode(w, p, 6 + usize::from(coded));
            four_mv_pattern(w, p, 0);
            residual(w, p, s, coded, rng);
        }
        _ => {
            mode(w, p, 2 + 2 * usize::from(coded));
            residual(w, p, s, coded, rng);
        }
    }
}

/// A macroblock of a field B picture (table 95).
pub(super) fn b_mb(w: &mut Writer, p: &Pic<'_>, s: &mut State, rng: &mut Rng) {
    let mixed = p.mv_mode == MvMode::Mixed;
    let kind = match rng.below(10) {
        0 => rng.below(2) as usize,
        1..=3 if mixed => 6 + rng.below(2) as usize,
        _ => 2 + rng.below(4) as usize,
    };
    mode(w, p, kind);
    let coded = matches!(kind, 1 | 4 | 5 | 7);
    if kind < 2 {
        return intra(w, p, s, coded, rng);
    }
    let forward = rng.one_in(3);
    w.bit(forward); // FORWARDBIT
    let four = kind >= 6;
    let mut how = 0;
    if !forward && !four {
        how = rng.below(3);
        w.code(["0", "10", "11"][how as usize]); // BMVTYPE: backward, direct, interpolated
    }
    let second = how == 2 && rng.one_in(2);
    if how == 2 {
        w.bit(second); // INTERPMVP
    }
    if four {
        let pattern = rng.below(16) as usize;
        four_mv_pattern(w, p, pattern);
        for _ in 0..pattern.count_ones() {
            field_mv(w, p, rng);
        }
    } else {
        if how != 1 && kind & 1 == 1 {
            field_mv(w, p, rng); // BMV1
        }
        if second {
            field_mv(w, p, rng); // BMV2
        }
    }
    residual(w, p, s, coded, rng);
}
