//! The inverse DCT (H.262 7.5 and Annex A), computed to give Annex A's saturated
//! mathematical integer-number IDCT itself: the real-number transform rounded to the nearest
//! integer, halves away from zero, and saturated to [-256, 255] (`docs/decisions/mpeg2-idct.md`).
//!
//! The transform is computed in single-precision floating point: for a block of its DC term and
//! (7, 7) alone, from those two; for a block of at most [`SPARSE`] coefficients, as the sum of
//! each times its basis ([`sparse`]); for any other, rows first, then columns ([`general`]).
//! Its error is bounded: each of the at most 17 roundings between a coefficient and a sample
//! (the basis values', each product's and each sum's) is within 2^-24 of the value rounded, and
//! no basis product exceeds 0.2405 in magnitude, so a sample is within
//! `17 * 2^-24 * 0.2405 * Σ|F|` of the real transform, under [`MARGIN`] times the block's sum of
//! coefficient magnitudes. A sample that far or less from a half could round either way, so it
//! is computed again exactly ([`exact`]): quantised coefficients make exact halves often, as the
//! basis values of rows and columns 0 and 4 multiply to ±1/8, and some sums lie within 10^-12 of
//! a half without being one. [`idct`] also takes fewer steps for blocks with coefficients only in
//! their top row or their left column. `crate::simd` runs the three ways with vector
//! instructions, and [`mod@reference`] is the transform as the decoder first computed it.

/// `0.5 * C(u) * cos((2x + 1)uπ/16)` for u (rows) and x (columns), with C(0) = 1/√2: the
/// one-dimensional basis, so a block's samples are `Σ F[v][u] * K[u][x] * K[v][y]`. The
/// values are `0.5 * cos(kπ/16)` for k = 1 to 7, rounded to single precision.
pub(crate) const K: [[f32; 8]; 8] = {
    const A: f32 = 0.353_553_38; // k = 4, and C(0) / 2
    const C1: f32 = 0.490_392_63;
    const C2: f32 = 0.461_939_75;
    const C3: f32 = 0.415_734_8;
    const C5: f32 = 0.277_785_12;
    const C6: f32 = 0.191_341_71;
    const C7: f32 = 0.097_545_16;
    [
        [A, A, A, A, A, A, A, A],
        [C1, C3, C5, C7, -C7, -C5, -C3, -C1],
        [C2, C6, -C6, -C2, -C2, -C6, C6, C2],
        [C3, -C7, -C1, -C5, C5, C1, C7, -C3],
        [A, -A, -A, A, A, -A, -A, A],
        [C5, -C1, C7, C3, -C3, -C7, C1, -C5],
        [C6, -C2, C2, -C6, -C6, C2, -C2, C6],
        [C7, -C5, C3, -C1, C1, -C3, C5, -C7],
    ]
};

/// How far a single-precision sample may be from the real transform, for each unit of the
/// block's sum of coefficient magnitudes: `17 * 2^-24 * 0.2405` is 2.44e-7, rounded up.
const MARGIN: f32 = 3e-7;

/// 1.5 × 2^23. A single-precision value `s` under 2^22 in magnitude plus this is `s` rounded to
/// an integer (halves to even), exactly as a sum of that size can hold, and the sum's bits less
/// this one's are that integer: rounding with additions alone, which vector instructions do
/// on every processor. Which way a half goes doesn't matter, as a sample within a margin of a
/// half is computed again exactly. Samples are under 2^15 in magnitude (`Σ|F| ≤ 64 × 2048`
/// times at most 0.2405).
pub(crate) const MAGIC: f32 = 12_582_912.0;

/// Rounds each of `sums` to the nearest integer, saturated to [-256, 255], into `out`, and
/// gives a bit for each sum that lies within `margin` of a half, whose rounding single
/// precision can't settle.
#[inline]
fn round(sums: &[f32; 8], margin: f32, out: &mut [i32]) -> u8 {
    let limit = 0.5 - margin;
    let mut near = 0;
    for ((o, &s), bit) in out.iter_mut().zip(sums).zip(0..8) {
        let t = s + MAGIC;
        near |= u8::from((s - (t - MAGIC)).abs() >= limit) << bit;
        *o = (t.to_bits() as i32 - MAGIC.to_bits() as i32).clamp(-256, 255);
    }
    near
}

/// `F / 8` rounded to the nearest integer, halves away from zero: the transform of a block
/// holding only its DC term `F`.
#[inline]
pub(crate) fn dc(f: i32) -> i32 {
    let r = (f.abs() + 4) >> 3;
    if f < 0 { -r } else { r }
}

/// How near a half a sample of a block whose coefficients' magnitudes sum to `sum` may lie
/// for single precision not to settle its rounding.
#[inline]
pub(crate) fn margin(sum: i32) -> f32 {
    MARGIN * sum as f32 + 1e-6
}

/// Whether `block` holds nothing but its DC term and the (7, 7) coefficient mismatch control
/// so often sets.
#[inline]
pub(crate) fn dc_only(block: &[i32; 64], rows: u8, cols: u8) -> bool {
    rows & !0x81 == 0
        && cols & !0x81 == 0
        && (block.get(7).copied().unwrap_or(0) | block.get(56).copied().unwrap_or(0)) == 0
}

/// Transforms `block` (row by row, `rows` and `cols` marking the rows and columns that hold a
/// nonzero coefficient, `sum` the sum of the coefficients' magnitudes) into `out`, the samples
/// row by row.
pub(crate) fn idct(block: &[i32; 64], rows: u8, cols: u8, sum: i32, out: &mut [i32; 64]) {
    let margin = margin(sum);
    let (first, last) = (
        block.first().copied().unwrap_or(0),
        block.last().copied().unwrap_or(0),
    );
    let dc_only = dc_only(block, rows, cols);
    let mut near = [0u8; 8];
    if dc_only {
        dc_and_corner(first, last, margin, out, &mut near);
    } else if rows == 1 {
        top_row(block, margin, out, &mut near);
    } else if cols == 1 {
        left_column(block, margin, out, &mut near);
    } else {
        general(block, rows, margin, out, &mut near);
    }
    if u64::from_ne_bytes(near) == 0 {
        return;
    }
    for (y, &bits) in near.iter().enumerate() {
        for x in (0..8).filter(|x| bits & (1 << x) != 0) {
            if let Some(o) = out.get_mut(y * 8 + x) {
                *o = exact::sample(block, x, y);
            }
        }
    }
}

/// `a * b + c`, with two roundings: fused multiply-add waits on its own decision
/// (`docs/decisions/mpeg2-idct.md`).
#[inline(always)]
fn madd(a: f32, b: f32, c: f32) -> f32 {
    a * b + c
}

/// `tmp = Σ_u coefs[u] K[u]`: one row's first pass.
#[inline]
fn row_pass(coefs: &[i32], tmp: &mut [f32; 8]) {
    for (&c, basis) in coefs.iter().zip(&K) {
        let c = c as f32;
        for (t, &k) in tmp.iter_mut().zip(basis) {
            *t = madd(c, k, *t);
        }
    }
}

/// A block whose coefficients are all in its top row: every row of samples is that row's
/// first pass times `K[0][y]`, the same for every y.
fn top_row(block: &[i32; 64], margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    let mut tmp = [0f32; 8];
    row_pass(block.get(..8).unwrap_or_default(), &mut tmp);
    let line = tmp.map(|t| t * K[0][0]);
    let (first, rest) = out.split_at_mut(8);
    let bits = round(&line, margin, first);
    for r in rest.as_chunks_mut::<8>().0 {
        r.copy_from_slice(first);
    }
    near.fill(bits);
}

/// A block whose coefficients are all in its left column: every column of samples is the
/// same, `Σ_v F[v][0] K[0][x] K[v][y]` for each y.
fn left_column(block: &[i32; 64], margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    let mut column = [0f32; 8];
    for (c, basis) in block.iter().step_by(8).zip(&K) {
        if *c != 0 {
            let c = *c as f32 * K[0][0];
            for (s, &k) in column.iter_mut().zip(basis) {
                *s = madd(c, k, *s);
            }
        }
    }
    let mut values = [0i32; 8];
    let bits = round(&column, margin, &mut values);
    for ((r, &v), (n, bit)) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&values)
        .zip(near.iter_mut().zip(0..8))
    {
        r.fill(v);
        *n = if bits & (1 << bit) != 0 { 0xFF } else { 0 };
    }
}

/// `K[7]` times `k`.
const fn times(k: f32) -> [f32; 8] {
    let r = K[7];
    [
        k * r[0],
        k * r[1],
        k * r[2],
        k * r[3],
        k * r[4],
        k * r[5],
        k * r[6],
        k * r[7],
    ]
}

/// `K[7][x] * K[7][y]` for every (y, x): the basis of the coefficient at (7, 7).
pub(crate) const CORNER: [[f32; 8]; 8] = {
    let r = K[7];
    [
        times(r[0]),
        times(r[1]),
        times(r[2]),
        times(r[3]),
        times(r[4]),
        times(r[5]),
        times(r[6]),
        times(r[7]),
    ]
};

/// A block holding only its DC term `f` and `corner` at (7, 7), as mismatch control often
/// leaves one. With no corner it is exact: `f / 8` rounded.
pub(crate) fn dc_and_corner(
    f: i32,
    corner: i32,
    margin: f32,
    out: &mut [i32; 64],
    near: &mut [u8; 8],
) {
    if corner == 0 {
        out.fill(dc(f).clamp(-256, 255));
        return;
    }
    let (base, corner) = (f as f32 * 0.125, corner as f32);
    for ((o, c), n) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&CORNER)
        .zip(near.iter_mut())
    {
        let mut line = [0f32; 8];
        for (l, &c) in line.iter_mut().zip(c) {
            *l = base + corner * c;
        }
        *n = round(&line, margin, o);
    }
}

mod exact;
mod passes;
pub(crate) mod reference;

pub(crate) use passes::{BASIS, SPARSE, general, sparse};

#[cfg(test)]
mod tests;
