//! The inverse transforms as the specification lists their steps (7.13), a row or a column at
//! a time in 64 bits: what the tests hold the decoder's own to, and what tells them whether
//! a stream keeps every value in the range a conformant one must.

use pieria_av1_tables::{COS128_LOOKUP, TRANSFORM_ROW_SHIFT};

use super::Transform;
use crate::consts::{tx_height_log2, tx_width_log2, txtype as t};
use crate::util::{at, idx, put, round2_64};

pub(super) mod dct;

/// The working array `T` of the one-dimensional transforms.
pub(in crate::transform) type Row = [i32; 64];

#[inline(always)]
fn get(row: &Row, i: usize) -> i64 {
    i64::from(at(row, i))
}

#[inline(always)]
fn set(row: &mut Row, i: usize, v: i64) {
    put(row, i, v as i32);
}

/// `cos128( angle )`.
fn cos128(angle: i32) -> i64 {
    let a = angle & 255;
    let look = |i: i32| i64::from(at(&COS128_LOOKUP, i as usize));
    match a {
        0..=64 => look(a),
        65..=128 => -look(128 - a),
        129..=192 => -look(a - 128),
        _ => look(256 - a),
    }
}

/// `sin128( angle )`.
fn sin128(angle: i32) -> i64 {
    cos128(angle - 64)
}

/// Notes whether `v` is representable by a signed integer of `bits` bits, as the
/// specification requires of a conformant stream (7.13.2.1, 7.13.2.6).
#[inline(always)]
fn conforms(v: i64, bits: u32) {
    if !(-(1i64 << (bits - 1))..1i64 << (bits - 1)).contains(&v) {
        crate::conform::broken();
    }
}

/// `B( a, b, angle, flip, r )`: a butterfly rotation, then an exchange if `flip`.
fn b(row: &mut Row, a: usize, bb: usize, angle: i32, flip: bool, r: u32) {
    let (ta, tb) = (get(row, a), get(row, bb));
    let x = round2_64(ta * cos128(angle) - tb * sin128(angle), 12);
    let y = round2_64(ta * sin128(angle) + tb * cos128(angle), 12);
    conforms(x, r);
    conforms(y, r);
    if flip {
        set(row, a, y);
        set(row, bb, x);
    } else {
        set(row, a, x);
        set(row, bb, y);
    }
}

/// `H( a, b, flip, r )`: a Hadamard rotation clamped to `r` bits.
fn h(row: &mut Row, a: usize, bb: usize, flip: bool, r: u32) {
    let (a, bb) = if flip { (bb, a) } else { (a, bb) };
    let (x, y) = (get(row, a), get(row, bb));
    let (low, high) = (-(1i64 << (r - 1)), (1i64 << (r - 1)) - 1);
    set(row, a, (x + y).clamp(low, high));
    set(row, bb, (x - y).clamp(low, high));
}

/// `brev( numBits, x )`.
fn brev(bits: u32, x: usize) -> usize {
    (0..bits).fold(0, |t, i| t + (((x >> i) & 1) << (bits - 1 - i)))
}

/// The inverse ADST4 process.
fn adst4(row: &mut Row, r: u32) {
    const SINPI: [i64; 4] = [1321, 2482, 3344, 3803];
    let [s1, s2, s3, s4] = SINPI;
    let (t0, t1, t2, t3) = (get(row, 0), get(row, 1), get(row, 2), get(row, 3));
    let b7 = t0 - t2 + t3;
    conforms(t0 - t2, r + 1);
    conforms(b7, r);
    let s0 = s1 * t0 + s4 * t2 + s2 * t3;
    let s_1 = s2 * t0 - s1 * t2 - s4 * t3;
    let s_3 = s3 * t1;
    let s_2 = s3 * b7;
    for v in [
        s1 * t0,
        s4 * t2,
        s2 * t3,
        s0,
        s_1,
        s_3,
        s_2,
        s0 + s_3,
        s_1 + s_3,
        s0 + s_1 - s_3,
    ] {
        conforms(v, r + 12);
    }
    set(row, 0, round2_64(s0 + s_3, 12));
    set(row, 1, round2_64(s_1 + s_3, 12));
    set(row, 2, round2_64(s_2, 12));
    set(row, 3, round2_64(s0 + s_1 - s_3, 12));
}

/// The inverse ADST input array permutation process.
fn adst_in(row: &mut Row, n: u32) {
    let copy = *row;
    let n0 = 1usize << n;
    for i in 0..n0 {
        let from = if i & 1 == 1 { i - 1 } else { n0 - i - 1 };
        put(row, i, at(&copy, from));
    }
}

/// The inverse ADST output array permutation process.
fn adst_out(row: &mut Row, n: u32) {
    let copy = *row;
    for i in 0..1usize << n {
        let a = (i >> 3) & 1;
        let bb = ((i >> 2) & 1) ^ ((i >> 3) & 1);
        let c = ((i >> 1) & 1) ^ ((i >> 2) & 1);
        let d = (i & 1) ^ ((i >> 1) & 1);
        let from = ((d << 3) | (c << 2) | (bb << 1) | a) >> (4 - n);
        let v = at(&copy, from);
        put(row, i, if i & 1 == 1 { v.wrapping_neg() } else { v });
    }
}

/// The inverse ADST8 process.
fn adst8(row: &mut Row, r: u32) {
    adst_in(row, 3);
    for i in 0..4 {
        b(row, 2 * i, 2 * i + 1, 60 - 16 * i as i32, true, r);
    }
    for i in 0..4 {
        h(row, i, 4 + i, false, r);
    }
    for i in 0..2 {
        b(row, 4 + 3 * i, 5 + i, 48 - 32 * i as i32, true, r);
    }
    for i in 0..2 {
        for j in 0..2 {
            h(row, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..2 {
        b(row, 2 + 4 * i, 3 + 4 * i, 32, true, r);
    }
    adst_out(row, 3);
}

/// The inverse ADST16 process.
fn adst16(row: &mut Row, r: u32) {
    adst_in(row, 4);
    for i in 0..8 {
        b(row, 2 * i, 2 * i + 1, 62 - 8 * i as i32, true, r);
    }
    for i in 0..8 {
        h(row, i, 8 + i, false, r);
    }
    for i in 0..2 {
        b(row, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true, r);
        b(row, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true, r);
    }
    for i in 0..4 {
        for j in 0..2 {
            h(row, 8 * j + i, 4 + 8 * j + i, false, r);
        }
    }
    for i in 0..2 {
        for j in 0..2 {
            b(
                row,
                4 + 8 * j + 3 * i,
                5 + 8 * j + i,
                48 - 32 * i as i32,
                true,
                r,
            );
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            h(row, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..4 {
        b(row, 2 + 4 * i, 3 + 4 * i, 32, true, r);
    }
    adst_out(row, 4);
}

/// The inverse ADST process for an array of `1 << n` entries.
fn adst(row: &mut Row, n: u32, r: u32) {
    match n {
        2 => adst4(row, r),
        3 => adst8(row, r),
        _ => adst16(row, r),
    }
}

/// The inverse Walsh-Hadamard transform process.
fn wht(row: &mut Row, shift: u32) {
    let mut a = at(row, 0) >> shift;
    let mut c = at(row, 1) >> shift;
    let mut d = at(row, 2) >> shift;
    let mut bb = at(row, 3) >> shift;
    a = a.wrapping_add(c);
    d = d.wrapping_sub(bb);
    let e = a.wrapping_sub(d) >> 1;
    bb = e.wrapping_sub(bb);
    c = e.wrapping_sub(c);
    a = a.wrapping_sub(bb);
    d = d.wrapping_add(c);
    row.get_mut(..4)
        .unwrap_or_default()
        .copy_from_slice(&[a, bb, c, d]);
}

/// The inverse identity transform process for an array of `1 << n` entries.
fn identity(row: &mut Row, n: u32) {
    for v in row.iter_mut().take(1 << n) {
        let x = i64::from(*v);
        *v = match n {
            2 => round2_64(x * 5793, 12),
            3 => x * 2,
            4 => round2_64(x * 11586, 12),
            _ => x * 4,
        } as i32;
    }
}

/// Which one-dimensional transform a pass runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dct,
    Adst,
    Identity,
    Wht,
}

/// The transforms of the row pass and of the column pass for `tx_type`.
fn kinds(tx_type: usize, lossless: bool) -> (Kind, Kind) {
    if lossless {
        return (Kind::Wht, Kind::Wht);
    }
    let row = match tx_type {
        t::DCT_DCT | t::ADST_DCT | t::FLIPADST_DCT | t::H_DCT => Kind::Dct,
        t::IDTX | t::V_DCT | t::V_ADST | t::V_FLIPADST => Kind::Identity,
        _ => Kind::Adst,
    };
    let col = match tx_type {
        t::DCT_DCT | t::DCT_ADST | t::DCT_FLIPADST | t::V_DCT => Kind::Dct,
        t::IDTX | t::H_DCT | t::H_ADST | t::H_FLIPADST => Kind::Identity,
        _ => Kind::Adst,
    };
    (row, col)
}

/// One pass over `row`, an array of `1 << n` entries.
fn pass(row: &mut Row, kind: Kind, n: u32, r: u32, wht_shift: u32) {
    match kind {
        Kind::Dct => dct::inverse(row, n, r),
        Kind::Adst => adst(row, n.min(4), r),
        Kind::Identity => identity(row, n.min(5)),
        Kind::Wht => wht(row, wht_shift),
    }
}

/// The 2D inverse transform process (7.13.3): `dequant` holds `Dequant`, the block's first 32
/// rows and columns a row after another, and `residual` takes `Residual`, a row after
/// another at the block's width.
pub(in crate::transform) fn inverse_2d(tr: &Transform, dequant: &[i32], residual: &mut [i32]) {
    let (log2_w, log2_h) = (tx_width_log2(tr.tx_size), tx_height_log2(tr.tx_size));
    let (w, h) = (1usize << log2_w, 1usize << log2_h);
    let (tw, th) = (w.min(32), h.min(32));
    let row_shift = if tr.lossless {
        0
    } else {
        idx(&TRANSFORM_ROW_SHIFT, tr.tx_size) as u32
    };
    let col_shift = if tr.lossless { 0 } else { 4 };
    let row_clamp = tr.bit_depth + 8;
    let col_clamp = (tr.bit_depth + 6).max(16);
    let (low, high) = (-(1i64 << (col_clamp - 1)), (1i64 << (col_clamp - 1)) - 1);
    let (row_kind, col_kind) = kinds(tr.tx_type, tr.lossless);
    let rectangular = log2_w.abs_diff(log2_h) == 1;
    for (i, out) in residual.chunks_exact_mut(w).take(h).enumerate() {
        if i >= th {
            // A row of zeros transforms to zeros.
            out.fill(0);
            continue;
        }
        let mut row: Row = [0; 64];
        let from = dequant.get(i * tw..(i + 1) * tw).unwrap_or_default();
        for (v, &c) in row.iter_mut().zip(from) {
            *v = if rectangular {
                round2_64(i64::from(c) * 2896, 12) as i32
            } else {
                c
            };
        }
        pass(&mut row, row_kind, log2_w as u32, row_clamp, 2);
        for (o, &v) in out.iter_mut().zip(&row) {
            *o = round2_64(i64::from(v), row_shift).clamp(low, high) as i32;
        }
    }
    for j in 0..w {
        let mut col: Row = [0; 64];
        for (i, v) in col.iter_mut().take(h).enumerate() {
            *v = at(residual, i * w + j);
        }
        pass(&mut col, col_kind, log2_h as u32, col_clamp, 0);
        for (i, &v) in col.iter().take(h).enumerate() {
            put(
                residual,
                i * w + j,
                round2_64(i64::from(v), col_shift) as i32,
            );
        }
    }
}

/// The samples of the block of `to` at `place` with the residual of `coefs` added, a row
/// after another, as [`add_inverse`](super::add_inverse) is to leave them.
pub(super) fn added<T: crate::plane::Sample>(
    tr: &Transform,
    coefs: &super::Coefs,
    to: &crate::plane::Plane<T>,
    [x, y]: [usize; 2],
) -> Vec<Vec<u16>> {
    let (w, h) = (
        1 << tx_width_log2(tr.tx_size),
        1 << tx_height_log2(tr.tx_size),
    );
    let (tw, th): (usize, usize) = (32.min(w), 32.min(h));
    let dequant: Vec<i32> = (0..tw * th)
        .map(|i| at(&coefs.values, (i % tw) * super::COEF_SIDE + i / tw))
        .collect();
    let mut residual = vec![0; w * h];
    inverse_2d(tr, &dequant, &mut residual);
    let (up_down, left_right) = super::flips(tr.tx_type);
    (0..h)
        .map(|i| {
            let from = if up_down { h - 1 - i } else { i };
            let row = to.row(x, y + i, w).iter().enumerate();
            row.map(|(j, &sample)| {
                let j = if left_right { w - 1 - j } else { j };
                let sum = Into::<i32>::into(sample).saturating_add(at(&residual, from * w + j));
                crate::util::clip1(sum, tr.bit_depth)
            })
            .collect()
        })
        .collect()
}

/// Holds the block of `to` at `place` to what [`added`] gave.
pub(super) fn check<T: crate::plane::Sample>(
    tr: &Transform,
    expected: &[Vec<u16>],
    to: &crate::plane::Plane<T>,
    [x, y]: [usize; 2],
) {
    for (i, row) in expected.iter().enumerate() {
        let got = to.row(x, y + i, row.len()).iter();
        let got: Vec<u16> = got.map(|&s| s.into()).collect();
        assert_eq!(got, *row, "row {i} of {tr:?}");
    }
}
