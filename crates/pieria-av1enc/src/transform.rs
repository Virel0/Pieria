//! The inverse transforms of section 7.13 for the square sizes 4 to 32: the DCT and ADST
//! butterflies step by step as 7.13.2 lists them, and the 2D process of 7.13.3 with its
//! shifts and clamps. The decoder runs exactly these on the coefficients the encoder sends,
//! so the encoder's reconstruction runs them too.

pub(crate) mod lanes;

use crate::tables::{COS128, TRANSFORM_ROW_SHIFT, tx_type};

#[cfg(any(test, feature = "twins"))]
pub(crate) use lanes::inverse_2d;
pub(crate) use lanes::inverse_2d_first;

/// The working array `T` of the 1D transforms, 32 entries for the sizes used here.
pub(crate) type Row = [i32; 32];

fn get(t: &Row, i: usize) -> i64 {
    i64::from(t.get(i).copied().unwrap_or(0))
}

fn set(t: &mut Row, i: usize, v: i64) {
    if let Some(x) = t.get_mut(i) {
        *x = v as i32;
    }
}

/// `cos128( angle )` (7.13.2.1).
fn cos128(angle: i32) -> i64 {
    let a = angle & 255;
    let look = |i: i32| i64::from(COS128.get(i as usize).copied().unwrap_or(0));
    match a {
        0..=64 => look(a),
        65..=128 => -look(128 - a),
        129..=192 => -look(a - 128),
        _ => look(256 - a),
    }
}

fn sin128(angle: i32) -> i64 {
    cos128(angle - 64)
}

fn round12(x: i64) -> i64 {
    (x + (1 << 11)) >> 12
}

/// Whether `v` is representable by a signed integer of `bits` bits.
fn fits(v: i64, bits: u32) -> bool {
    (-(1i64 << (bits - 1))..1i64 << (bits - 1)).contains(&v)
}

/// `B( a, b, angle, flip, r )`: a butterfly rotation, then a swap if `flip`. A result that
/// isn't representable in `r` bits breaks a requirement of bitstream conformance (7.13.2.1)
/// and clears `ok`.
fn b(t: &mut Row, a: usize, bb: usize, angle: i32, flip: bool, r: u32, ok: &mut bool) {
    let (ta, tb) = (get(t, a), get(t, bb));
    let x = ta * cos128(angle) - tb * sin128(angle);
    let y = ta * sin128(angle) + tb * cos128(angle);
    let (x, y) = (round12(x), round12(y));
    *ok &= fits(x, r) && fits(y, r);
    if flip {
        set(t, a, y);
        set(t, bb, x);
    } else {
        set(t, a, x);
        set(t, bb, y);
    }
}

/// `H( a, b, flip, r )`: a Hadamard rotation clamped to `r` bits.
fn h(t: &mut Row, a: usize, bb: usize, flip: bool, r: u32) {
    let (a, bb) = if flip { (bb, a) } else { (a, bb) };
    let (x, y) = (get(t, a), get(t, bb));
    let lo = -(1i64 << (r - 1));
    let hi = (1i64 << (r - 1)) - 1;
    set(t, a, (x + y).clamp(lo, hi));
    set(t, bb, (x - y).clamp(lo, hi));
}

/// The working array of a 1D transform and the steps 7.13.2 builds the transforms from, so
/// that one list of steps serves a single row ([`Single`]) and several rows or columns at
/// once ([`lanes::Wide`]).
pub(crate) trait Steps {
    /// `T[ i ] = copy[ from( i ) ]` for `i` below `count`, `copy` being `T` as it was.
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize);
    /// `B( a, b, angle, flip )`.
    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool);
    /// `H( a, b, flip )`.
    fn h(&mut self, a: usize, bb: usize, flip: bool);
    /// `T[ i ] = -T[ i ]`.
    fn negate(&mut self, i: usize);
    /// The inverse ADST4 of 7.13.2.6 on `T[ 0..4 ]`.
    fn adst4(&mut self);
}

/// One row or column: values of up to 64 bits, held to `r` bits, `ok` cleared by any that
/// breaks a requirement of bitstream conformance.
struct Single<'a> {
    t: &'a mut Row,
    r: u32,
    ok: &'a mut bool,
}

impl Steps for Single<'_> {
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize) {
        let copy = *self.t;
        for i in 0..count {
            set(self.t, i, get(&copy, from(i)));
        }
    }

    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool) {
        b(self.t, a, bb, angle, flip, self.r, self.ok);
    }

    fn h(&mut self, a: usize, bb: usize, flip: bool) {
        h(self.t, a, bb, flip, self.r);
    }

    fn negate(&mut self, i: usize) {
        set(self.t, i, -get(self.t, i));
    }

    fn adst4(&mut self) {
        iadst4(self.t, self.r, self.ok);
    }
}

/// `brev( numBits, x )`.
fn brev(bits: u32, x: usize) -> usize {
    (0..bits).fold(0, |t, i| t | (((x >> i) & 1) << (bits - 1 - i)))
}

/// The inverse DCT of 7.13.2.3 for `n` from 2 to 5, in place on `T[0..1 << n]`.
pub(crate) fn idct(t: &mut Row, n: u32, r: u32, ok: &mut bool) {
    idct_steps(&mut Single { t, r, ok }, n);
}

/// [`idct`]'s ordered steps.
fn idct_steps(t: &mut impl Steps, n: u32) {
    t.permute(1 << n, |i| brev(n, i));
    if n >= 5 {
        for i in 0..8 {
            t.b(16 + i, 31 - i, 6 + ((brev(3, 7 - i) as i32) << 3), false);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            t.b(8 + i, 15 - i, 12 + ((brev(2, 3 - i) as i32) << 4), false);
        }
    }
    if n >= 5 {
        for i in 0..8 {
            t.h(16 + 2 * i, 17 + 2 * i, i & 1 == 1);
        }
    }
    if n >= 3 {
        for i in 0..2 {
            t.b(4 + i, 7 - i, 56 - 32 * i as i32, false);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            t.h(8 + 2 * i, 9 + 2 * i, i & 1 == 1);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..2 {
                let angle = 24 + ((j as i32) << 6) + ((1 - i as i32) << 5);
                t.b(30 - 4 * i - j, 17 + 4 * i + j, angle, true);
            }
        }
    }
    for i in 0..2 {
        t.b(2 * i, 2 * i + 1, 32 + 16 * i as i32, i == 0);
    }
    if n >= 3 {
        for i in 0..2 {
            t.h(4 + 2 * i, 5 + 2 * i, i == 1);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            t.b(14 - i, 9 + i, 48 + 64 * i as i32, true);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            for j in 0..2 {
                t.h(16 + 4 * i + j, 19 + 4 * i - j, i & 1 == 1);
            }
        }
    }
    idct_tail(t, n);
}

/// The second half of 7.13.2.3's ordered steps, as far as 32 points go (the last two are
/// for 64 points only).
fn idct_tail(t: &mut impl Steps, n: u32) {
    for i in 0..2 {
        t.h(i, 3 - i, false);
    }
    if n >= 3 {
        t.b(6, 5, 32, true);
    }
    if n >= 4 {
        for i in 0..2 {
            for j in 0..2 {
                t.h(8 + 4 * i + j, 11 + 4 * i - j, i == 1);
            }
        }
    }
    if n >= 5 {
        for i in 0..4 {
            t.b(29 - i, 18 + i, 48 + ((i as i32) >> 1) * 64, true);
        }
    }
    if n >= 3 {
        for i in 0..4 {
            t.h(i, 7 - i, false);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            t.b(13 - i, 10 + i, 32, true);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..4 {
                t.h(16 + i * 8 + j, 23 + i * 8 - j, i == 1);
            }
        }
    }
    if n >= 4 {
        for i in 0..8 {
            t.h(i, 15 - i, false);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            t.b(27 - i, 20 + i, 32, true);
        }
        for i in 0..16 {
            t.h(i, 31 - i, false);
        }
    }
}

/// The inverse ADST4 of 7.13.2.6. Values outside the ranges it requires (`s` and `x` in
/// `r + 12` bits, `a7` in `r + 1`, `b7` in `r`) clear `ok`.
fn iadst4(t: &mut Row, r: u32, ok: &mut bool) {
    const SINPI_1_9: i64 = 1321;
    const SINPI_2_9: i64 = 2482;
    const SINPI_3_9: i64 = 3344;
    const SINPI_4_9: i64 = 3803;
    let (t0, t1, t2, t3) = (get(t, 0), get(t, 1), get(t, 2), get(t, 3));
    // Every value stored in `s` and `x`, in the order the process stores them.
    let s0 = SINPI_1_9 * t0;
    let s1 = SINPI_2_9 * t0;
    let s2 = SINPI_3_9 * t1;
    let s3 = SINPI_4_9 * t2;
    let s4 = SINPI_1_9 * t2;
    let s5 = SINPI_2_9 * t3;
    let s6 = SINPI_4_9 * t3;
    let a7 = t0 - t2;
    let b7 = a7 + t3;
    let s0b = s0 + s3;
    let s1b = s1 - s4;
    let s3b = s2;
    let s2b = SINPI_3_9 * b7;
    let s0c = s0b + s5;
    let s1c = s1b - s6;
    let x0 = s0c + s3b;
    let x1 = s1c + s3b;
    let x2 = s2b;
    let x3a = s0c + s1c;
    let x3 = x3a - s3b;
    let stored = [
        s0, s1, s2, s3, s4, s5, s6, s0b, s1b, s3b, s2b, s0c, s1c, x0, x1, x2, x3a, x3,
    ];
    *ok &= fits(a7, r + 1) && fits(b7, r) && stored.iter().all(|&v| fits(v, r + 12));
    set(t, 0, round12(x0));
    set(t, 1, round12(x1));
    set(t, 2, round12(x2));
    set(t, 3, round12(x3));
}

/// The ADST input permutation of 7.13.2.4.
fn adst_in(t: &mut impl Steps, n: u32) {
    let n0 = 1usize << n;
    t.permute(n0, |i| if i & 1 == 1 { i - 1 } else { n0 - i - 1 });
}

/// The ADST output permutation of 7.13.2.5.
fn adst_out(t: &mut impl Steps, n: u32) {
    let n0 = 1usize << n;
    t.permute(n0, |i| {
        let a = (i >> 3) & 1;
        let bb = ((i >> 2) & 1) ^ ((i >> 3) & 1);
        let c = ((i >> 1) & 1) ^ ((i >> 2) & 1);
        let d = (i & 1) ^ ((i >> 1) & 1);
        ((d << 3) | (c << 2) | (bb << 1) | a) >> (4 - n)
    });
    for i in (1..n0).step_by(2) {
        t.negate(i);
    }
}

/// The inverse ADST8 of 7.13.2.7.
fn iadst8(t: &mut impl Steps) {
    adst_in(t, 3);
    for i in 0..4 {
        t.b(2 * i, 2 * i + 1, 60 - 16 * i as i32, true);
    }
    for i in 0..4 {
        t.h(i, 4 + i, false);
    }
    for i in 0..2 {
        t.b(4 + 3 * i, 5 + i, 48 - 32 * i as i32, true);
    }
    for i in 0..2 {
        for j in 0..2 {
            t.h(4 * j + i, 2 + 4 * j + i, false);
        }
    }
    for i in 0..2 {
        t.b(2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out(t, 3);
}

/// The inverse ADST16 of 7.13.2.8.
fn iadst16(t: &mut impl Steps) {
    adst_in(t, 4);
    for i in 0..8 {
        t.b(2 * i, 2 * i + 1, 62 - 8 * i as i32, true);
    }
    for i in 0..8 {
        t.h(i, 8 + i, false);
    }
    for i in 0..2 {
        t.b(8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true);
        t.b(13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true);
    }
    for i in 0..4 {
        for j in 0..2 {
            t.h(8 * j + i, 4 + 8 * j + i, false);
        }
    }
    for i in 0..2 {
        for j in 0..2 {
            t.b(4 + 8 * j + 3 * i, 5 + 8 * j + i, 48 - 32 * i as i32, true);
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            t.h(4 * j + i, 2 + 4 * j + i, false);
        }
    }
    for i in 0..4 {
        t.b(2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out(t, 4);
}

/// The inverse ADST of 7.13.2.9, `n` from 2 to 4.
pub(crate) fn iadst(t: &mut Row, n: u32, r: u32, ok: &mut bool) {
    iadst_steps(&mut Single { t, r, ok }, n);
}

/// [`iadst`]'s ordered steps.
fn iadst_steps(t: &mut impl Steps, n: u32) {
    match n {
        2 => t.adst4(),
        3 => iadst8(t),
        _ => iadst16(t),
    }
}

/// One 1D inverse transform: ADST if `adst`, else DCT. `ok` is cleared if a value breaks the
/// ranges 7.13.2 requires of a conformant bitstream.
pub(crate) fn inverse_1d(t: &mut Row, n: u32, adst: bool, r: u32, ok: &mut bool) {
    if adst {
        iadst(t, n, r, ok)
    } else {
        idct(t, n, r, ok)
    }
}

/// The 2D inverse transform of 7.13.3 for the square transform `4 << tx` wide (`tx` 0 to 3,
/// `TX_4X4` to `TX_32X32`) of type `kind`, not lossless: `dequant` holds the coefficients by
/// rows (`Dequant[ i ][ j ]` at `i * w + j`), and `residual` gets the result the same way.
/// Gives whether every value stayed in the ranges 7.13.2 requires: coefficients that break
/// them make a stream that isn't conformant, which decoders may reconstruct differently, so
/// an encoder must not send them. One row, then one column, at a time: what [`inverse_2d`]
/// is held to.
#[must_use]
pub(crate) fn inverse_2d_single(
    dequant: &[i32],
    tx: usize,
    kind: u8,
    bit_depth: u8,
    residual: &mut [i32],
) -> bool {
    let mut ok = true;
    let n = tx as u32 + 2;
    let w = 1usize << n;
    let row_shift = u32::from(TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0));
    let row_clamp = u32::from(bit_depth) + 8;
    let col_clamp = (u32::from(bit_depth) + 6).max(16);
    let column_adst = matches!(kind, tx_type::ADST_DCT | tx_type::ADST_ADST);
    let row_adst = matches!(kind, tx_type::DCT_ADST | tx_type::ADST_ADST);
    let lo = -(1i32 << (col_clamp - 1));
    let hi = (1i32 << (col_clamp - 1)) - 1;
    for (input, output) in dequant.chunks(w).zip(residual.chunks_mut(w)).take(w) {
        let mut t: Row = [0; 32];
        t.iter_mut().zip(input).for_each(|(t, &d)| *t = d);
        inverse_1d(&mut t, n, row_adst, row_clamp, &mut ok);
        for (o, &v) in output.iter_mut().zip(&t) {
            *o = round2(v, row_shift).clamp(lo, hi);
        }
    }
    for j in 0..w {
        let mut t: Row = [0; 32];
        for (i, x) in t.iter_mut().enumerate().take(w) {
            *x = residual.get(i * w + j).copied().unwrap_or(0);
        }
        inverse_1d(&mut t, n, column_adst, col_clamp, &mut ok);
        for (i, &v) in t.iter().enumerate().take(w) {
            if let Some(o) = residual.get_mut(i * w + j) {
                *o = round2(v, 4);
            }
        }
    }
    ok
}

/// [`inverse_2d_single`] with the DCT both ways of coefficients that are all zero but the
/// first, `first`: its row once, then one column for each value the row gives, which is one
/// value for the whole row, so two transforms of one row stand for the block's.
#[must_use]
pub(crate) fn inverse_2d_alone(first: i32, tx: usize, bit_depth: u8, residual: &mut [i32]) -> bool {
    let mut ok = true;
    let n = tx as u32 + 2;
    let w = 1usize << n;
    let row_shift = u32::from(TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0));
    let row_clamp = u32::from(bit_depth) + 8;
    let col_clamp = (u32::from(bit_depth) + 6).max(16);
    let (lo, hi) = (-(1i32 << (col_clamp - 1)), (1i32 << (col_clamp - 1)) - 1);
    let mut row: Row = [0; 32];
    if let Some(t) = row.first_mut() {
        *t = first;
    }
    inverse_1d(&mut row, n, false, row_clamp, &mut ok);
    let row = row.map(|v| round2(v, row_shift).clamp(lo, hi));
    // The column of the value before, kept while the values stay the same.
    let mut made: Option<(i32, Row)> = None;
    for (j, &top) in row.iter().enumerate().take(w) {
        let column = match made {
            Some((value, column)) if value == top => column,
            _ => {
                let mut t: Row = [0; 32];
                if let Some(t) = t.first_mut() {
                    *t = top;
                }
                inverse_1d(&mut t, n, false, col_clamp, &mut ok);
                t.map(|v| round2(v, 4))
            }
        };
        made = Some((top, column));
        for (line, v) in residual.chunks_mut(w).zip(column).take(w) {
            if let Some(o) = line.get_mut(j) {
                *o = v;
            }
        }
    }
    ok && residual.len() >= w * w
}

/// `Round2( x, n )` (4.7).
pub(crate) fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

#[cfg(test)]
mod tests;
