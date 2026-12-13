//! The inverse transforms of section 7.13 for the square sizes 4 to 32: the DCT and ADST
//! butterflies step by step as 7.13.2 lists them, and the 2D process of 7.13.3 with its
//! shifts and clamps. The decoder runs exactly these on the coefficients the encoder sends,
//! so the encoder's reconstruction runs them too.

use crate::tables::{COS128, TRANSFORM_ROW_SHIFT, tx_type};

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

/// `B( a, b, angle, flip, r )`: a butterfly rotation, then a swap if `flip`.
fn b(t: &mut Row, a: usize, bb: usize, angle: i32, flip: bool) {
    let (ta, tb) = (get(t, a), get(t, bb));
    let x = ta * cos128(angle) - tb * sin128(angle);
    let y = ta * sin128(angle) + tb * cos128(angle);
    let (x, y) = (round12(x), round12(y));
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

/// `brev( numBits, x )`.
fn brev(bits: u32, x: usize) -> usize {
    (0..bits).fold(0, |t, i| t | (((x >> i) & 1) << (bits - 1 - i)))
}

/// The inverse DCT of 7.13.2.3 for `n` from 2 to 5, in place on `T[0..1 << n]`.
pub(crate) fn idct(t: &mut Row, n: u32, r: u32) {
    let copy = *t;
    for i in 0..(1usize << n) {
        set(t, i, get(&copy, brev(n, i)));
    }
    if n >= 5 {
        for i in 0..8 {
            b(t, 16 + i, 31 - i, 6 + ((brev(3, 7 - i) as i32) << 3), false);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            b(t, 8 + i, 15 - i, 12 + ((brev(2, 3 - i) as i32) << 4), false);
        }
    }
    if n >= 5 {
        for i in 0..8 {
            h(t, 16 + 2 * i, 17 + 2 * i, i & 1 == 1, r);
        }
    }
    if n >= 3 {
        for i in 0..2 {
            b(t, 4 + i, 7 - i, 56 - 32 * i as i32, false);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            h(t, 8 + 2 * i, 9 + 2 * i, i & 1 == 1, r);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..2 {
                let angle = 24 + ((j as i32) << 6) + ((1 - i as i32) << 5);
                b(t, 30 - 4 * i - j, 17 + 4 * i + j, angle, true);
            }
        }
    }
    for i in 0..2 {
        b(t, 2 * i, 2 * i + 1, 32 + 16 * i as i32, i == 0);
    }
    if n >= 3 {
        for i in 0..2 {
            h(t, 4 + 2 * i, 5 + 2 * i, i == 1, r);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            b(t, 14 - i, 9 + i, 48 + 64 * i as i32, true);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            for j in 0..2 {
                h(t, 16 + 4 * i + j, 19 + 4 * i - j, i & 1 == 1, r);
            }
        }
    }
    idct_tail(t, n, r);
}

/// The second half of 7.13.2.3's ordered steps, as far as 32 points go (the last two are
/// for 64 points only).
fn idct_tail(t: &mut Row, n: u32, r: u32) {
    for i in 0..2 {
        h(t, i, 3 - i, false, r);
    }
    if n >= 3 {
        b(t, 6, 5, 32, true);
    }
    if n >= 4 {
        for i in 0..2 {
            for j in 0..2 {
                h(t, 8 + 4 * i + j, 11 + 4 * i - j, i == 1, r);
            }
        }
    }
    if n >= 5 {
        for i in 0..4 {
            b(t, 29 - i, 18 + i, 48 + ((i as i32) >> 1) * 64, true);
        }
    }
    if n >= 3 {
        for i in 0..4 {
            h(t, i, 7 - i, false, r);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            b(t, 13 - i, 10 + i, 32, true);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..4 {
                h(t, 16 + i * 8 + j, 23 + i * 8 - j, i == 1, r);
            }
        }
    }
    if n >= 4 {
        for i in 0..8 {
            h(t, i, 15 - i, false, r);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            b(t, 27 - i, 20 + i, 32, true);
        }
        for i in 0..16 {
            h(t, i, 31 - i, false, r);
        }
    }
}

/// The inverse ADST4 of 7.13.2.6.
fn iadst4(t: &mut Row) {
    const SINPI_1_9: i64 = 1321;
    const SINPI_2_9: i64 = 2482;
    const SINPI_3_9: i64 = 3344;
    const SINPI_4_9: i64 = 3803;
    let (t0, t1, t2, t3) = (get(t, 0), get(t, 1), get(t, 2), get(t, 3));
    let mut s0 = SINPI_1_9 * t0;
    let mut s1 = SINPI_2_9 * t0;
    let mut s2 = SINPI_3_9 * t1;
    let mut s3 = SINPI_4_9 * t2;
    let s4 = SINPI_1_9 * t2;
    let s5 = SINPI_2_9 * t3;
    let s6 = SINPI_4_9 * t3;
    let a7 = t0 - t2;
    let b7 = a7 + t3;
    s0 += s3;
    s1 -= s4;
    s3 = s2;
    s2 = SINPI_3_9 * b7;
    s0 += s5;
    s1 -= s6;
    let x0 = s0 + s3;
    let x1 = s1 + s3;
    let x2 = s2;
    let x3 = s0 + s1 - s3;
    set(t, 0, round12(x0));
    set(t, 1, round12(x1));
    set(t, 2, round12(x2));
    set(t, 3, round12(x3));
}

/// The ADST input permutation of 7.13.2.4.
fn adst_in(t: &mut Row, n: u32) {
    let n0 = 1usize << n;
    let copy = *t;
    for i in 0..n0 {
        let idx = if i & 1 == 1 { i - 1 } else { n0 - i - 1 };
        set(t, i, get(&copy, idx));
    }
}

/// The ADST output permutation of 7.13.2.5.
fn adst_out(t: &mut Row, n: u32) {
    let n0 = 1usize << n;
    let copy = *t;
    for i in 0..n0 {
        let a = (i >> 3) & 1;
        let bb = ((i >> 2) & 1) ^ ((i >> 3) & 1);
        let c = ((i >> 1) & 1) ^ ((i >> 2) & 1);
        let d = (i & 1) ^ ((i >> 1) & 1);
        let idx = ((d << 3) | (c << 2) | (bb << 1) | a) >> (4 - n);
        let v = get(&copy, idx);
        set(t, i, if i & 1 == 1 { -v } else { v });
    }
}

/// The inverse ADST8 of 7.13.2.7.
fn iadst8(t: &mut Row, r: u32) {
    adst_in(t, 3);
    for i in 0..4 {
        b(t, 2 * i, 2 * i + 1, 60 - 16 * i as i32, true);
    }
    for i in 0..4 {
        h(t, i, 4 + i, false, r);
    }
    for i in 0..2 {
        b(t, 4 + 3 * i, 5 + i, 48 - 32 * i as i32, true);
    }
    for i in 0..2 {
        for j in 0..2 {
            h(t, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..2 {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out(t, 3);
}

/// The inverse ADST16 of 7.13.2.8.
fn iadst16(t: &mut Row, r: u32) {
    adst_in(t, 4);
    for i in 0..8 {
        b(t, 2 * i, 2 * i + 1, 62 - 8 * i as i32, true);
    }
    for i in 0..8 {
        h(t, i, 8 + i, false, r);
    }
    for i in 0..2 {
        b(t, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i as i32, true);
        b(t, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i as i32, true);
    }
    for i in 0..4 {
        for j in 0..2 {
            h(t, 8 * j + i, 4 + 8 * j + i, false, r);
        }
    }
    for i in 0..2 {
        for j in 0..2 {
            b(
                t,
                4 + 8 * j + 3 * i,
                5 + 8 * j + i,
                48 - 32 * i as i32,
                true,
            );
        }
    }
    for i in 0..2 {
        for j in 0..4 {
            h(t, 4 * j + i, 2 + 4 * j + i, false, r);
        }
    }
    for i in 0..4 {
        b(t, 2 + 4 * i, 3 + 4 * i, 32, true);
    }
    adst_out(t, 4);
}

/// The inverse ADST of 7.13.2.9, `n` from 2 to 4.
pub(crate) fn iadst(t: &mut Row, n: u32, r: u32) {
    match n {
        2 => iadst4(t),
        3 => iadst8(t, r),
        _ => iadst16(t, r),
    }
}

/// One 1D inverse transform: ADST if `adst`, else DCT.
pub(crate) fn inverse_1d(t: &mut Row, n: u32, adst: bool, r: u32) {
    if adst { iadst(t, n, r) } else { idct(t, n, r) }
}

/// The 2D inverse transform of 7.13.3 for the square transform `4 << tx` wide (`tx` 0 to 3,
/// `TX_4X4` to `TX_32X32`) of type `kind`, not lossless: `dequant` holds the coefficients by
/// rows (`Dequant[ i ][ j ]` at `i * w + j`), and `residual` gets the result the same way.
pub(crate) fn inverse_2d(
    dequant: &[i32],
    tx: usize,
    kind: u8,
    bit_depth: u8,
    residual: &mut [i32],
) {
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
        inverse_1d(&mut t, n, row_adst, row_clamp);
        for (o, &v) in output.iter_mut().zip(&t) {
            *o = round2(v, row_shift).clamp(lo, hi);
        }
    }
    for j in 0..w {
        let mut t: Row = [0; 32];
        for (i, x) in t.iter_mut().enumerate().take(w) {
            *x = residual.get(i * w + j).copied().unwrap_or(0);
        }
        inverse_1d(&mut t, n, column_adst, col_clamp);
        for (i, &v) in t.iter().enumerate().take(w) {
            if let Some(o) = residual.get_mut(i * w + j) {
                *o = round2(v, 4);
            }
        }
    }
}

/// `Round2( x, n )` (4.7).
pub(crate) fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

#[cfg(test)]
mod tests;
