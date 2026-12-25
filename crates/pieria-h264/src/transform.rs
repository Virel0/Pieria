//! Scaling and transform decoding (ITU-T H.264, 8.5): the level scales a picture's scaling lists
//! give, scaling of each block's coefficients, the inverse transforms of 4x4 and 8x8 blocks and
//! of the DC coefficients of Intra_16x16 luma and of chroma, and adding the residual to the
//! prediction.
//!
//! Coefficients are held in raster order. A conformant stream keeps every scaled coefficient
//! within 8 bits more than its samples have, 16 at 8 bits (8.5.12.1); a damaged one may not, so
//! each is clamped there, which keeps the transforms' sums within 32 bits and changes nothing in
//! a conformant stream.

use std::marker::PhantomData;

use pieria_headers::h264::ScalingLists;

use crate::sample::{Kernels, Sample};
use crate::tables::{ZIGZAG_4X4, ZIGZAG_8X8, norm_4x4, norm_8x8};

/// The level scales of a picture: `LevelScale4x4` for each of the six 4x4 scaling lists (intra
/// Y, Cb, Cr, inter Y, Cb, Cr) and `LevelScale8x8` for the two 8x8 luma lists (intra, inter),
/// each for `QP % 6`, in raster order (8.5.9).
#[derive(Debug, Clone)]
pub(crate) struct LevelScales {
    pub(crate) s4: [[[i32; 16]; 6]; 6],
    pub(crate) s8: [[[i32; 64]; 6]; 2],
}

impl LevelScales {
    /// The scales of `lists`, whose lists are in scan order.
    pub(crate) fn new(lists: &ScalingLists) -> Self {
        let mut s4 = [[[0; 16]; 6]; 6];
        for (list, scales) in lists.list_4x4.iter().zip(s4.iter_mut()) {
            for (m, scale) in scales.iter_mut().enumerate() {
                for (&weight, &pos) in list.iter().zip(&ZIGZAG_4X4) {
                    let pos = usize::from(pos);
                    if let Some(s) = scale.get_mut(pos) {
                        *s = i32::from(weight) * i32::from(norm_4x4(m, pos));
                    }
                }
            }
        }
        let mut s8 = [[[0; 64]; 6]; 2];
        // Table 7-2's 8x8 order: intra Y, inter Y, then the chroma lists 4:4:4 alone uses.
        for (list, scales) in lists.list_8x8.iter().zip(s8.iter_mut()) {
            for (m, scale) in scales.iter_mut().enumerate() {
                for (&weight, &pos) in list.iter().zip(&ZIGZAG_8X8) {
                    let pos = usize::from(pos);
                    if let Some(s) = scale.get_mut(pos) {
                        *s = i32::from(weight) * i32::from(norm_8x8(m, pos));
                    }
                }
            }
        }
        Self { s4, s8 }
    }
}

/// A value clamped as a conformant stream's scaled coefficients are for samples `S`: to 16 bits
/// at 8 bits.
#[inline]
fn clamp<S: Sample>(v: i64) -> i32 {
    let most = i64::from(S::COEFFS);
    v.clamp(-most, most - 1) as i32
}

/// How the levels of a block are scaled (8.5.12.1, 8.5.13.1): its list's scales for `qp % 6`
/// by raster position, and what `qp / 6` and the block's size multiply them by.
///
/// Both of the clauses' forms are one: with `q` for `qp / 6` and `b` 4 for a 4x4 block or 6 for
/// an 8x8 one, `(c * s + 2^(b - 1 - q)) >> (b - q)` below `q = b` and `(c * s) << (q - b)` from
/// it on are both `(c * s * 2^(q + 6 - b) + 32) >> 6`. Below, numerator and denominator are
/// multiplied by the same power of two; from `q = b` on the product is a multiple of 64, which
/// the 32 added can't carry past. One form asks for no shift by a count held in a register and
/// keeps two values through a block's levels where the two forms kept four.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scale<'a, S = u8> {
    table: &'a [i32],
    /// `2^(qp / 6 + 6 - b)`.
    by: i64,
    /// The samples the block's residual is added to, which say how large a scaled level is.
    of: PhantomData<S>,
}

impl<'a, S: Sample> Scale<'a, S> {
    /// The scaling of a 4x4 block at `qp` (`QP'Y` or `QP'C`) with `table`.
    pub(crate) fn of_4x4(table: &'a [i32; 16], qp: u8) -> Self {
        Self::with(table, u32::from(qp / 6), 4)
    }

    /// The scaling of an 8x8 block at `qp` with `table`.
    pub(crate) fn of_8x8(table: &'a [i32; 64], qp: u8) -> Self {
        Self::with(table, u32::from(qp / 6), 6)
    }

    /// The scaling where `qp / 6` is `shift` and the transform's sums carry `bits` more, 4 or
    /// 6. A QP is at most 51 at 8 bits, so `shift` is at most 8, and 63 at 10, which makes it 10.
    fn with(table: &'a [i32], shift: u32, bits: u32) -> Self {
        Self {
            table,
            by: 1
                << (shift + 6)
                    .saturating_sub(bits)
                    .min(10 + S::QP_BD_OFFSET as u32 / 6),
            of: PhantomData,
        }
    }

    /// Level `level` at raster position `p`, scaled. A level is within 19 bits and a scale
    /// within 14, so the product by at most `2^12` is far inside 64 bits.
    #[inline(always)]
    pub(crate) fn apply(&self, level: i32, p: usize) -> i32 {
        let s = self.table.get(p).copied().unwrap_or(0);
        let product = i64::from(level) * i64::from(s);
        clamp::<S>(product.wrapping_mul(self.by).wrapping_add(32) >> 6)
    }
}

/// Scales a 4x4 block's coefficients (8.5.12.1) at `qp` with `scale` (its list's scales for
/// `qp % 6`), leaving the DC coefficient alone when `dc_apart` says it was scaled with the
/// other blocks' DC terms. The decoder scales each level as it reads it ([`Scale`]).
#[cfg(test)]
pub(crate) fn scale_4x4(c: &mut [i32; 16], scale: &[i32; 16], qp: u8, dc_apart: bool) {
    let s: Scale<'_> = Scale::of_4x4(scale, qp);
    for (p, v) in c.iter_mut().enumerate().skip(usize::from(dc_apart)) {
        *v = s.apply(*v, p);
    }
}

/// Scales an 8x8 block's coefficients (8.5.13.1) at `qp` with `scale`.
#[cfg(test)]
pub(crate) fn scale_8x8(c: &mut [i32; 64], scale: &[i32; 64], qp: u8) {
    let s: Scale<'_> = Scale::of_8x8(scale, qp);
    for (p, v) in c.iter_mut().enumerate() {
        *v = s.apply(*v, p);
    }
}

/// [`luma_dc_of`] at 8 bits.
#[cfg(test)]
pub(crate) fn luma_dc(c: &mut [i32; 16], scale: i32, qp: u8) {
    luma_dc_of::<u8>(c, scale, qp);
}

/// The inverse transform of Intra_16x16's luma DC coefficients and their scaling (8.5.10):
/// `c` in raster order of the 4x4 blocks, `scale` `LevelScale4x4(QP % 6, 0, 0)`.
pub(crate) fn luma_dc_of<S: Sample>(c: &mut [i32; 16], scale: i32, qp: u8) {
    let mut f = [0i64; 16];
    hadamard_4x4(c, &mut f);
    let shift = u32::from(qp / 6);
    for (v, &f) in c.iter_mut().zip(&f) {
        let product = f * i64::from(scale);
        *v = clamp::<S>(if shift >= 6 {
            product << (shift - 6)
        } else {
            (product + (1 << (5 - shift))) >> (6 - shift)
        });
    }
}

/// `A c A` with A the 4x4 matrix of 8-320, rows then columns.
// Always inlined, as `coeff_token` of `cavlc.rs` is and for the same reason.
#[inline(always)]
fn hadamard_4x4(c: &[i32; 16], f: &mut [i64; 16]) {
    let mut t = [0i64; 16];
    for (row, out) in c
        .as_chunks::<4>()
        .0
        .iter()
        .zip(t.as_chunks_mut::<4>().0.iter_mut())
    {
        let [a, b, cc, d] = row.map(i64::from);
        *out = [
            a + b + cc + d,
            a + b - cc - d,
            a - b - cc + d,
            a - b + cc - d,
        ];
    }
    for col in 0..4 {
        let at = |r: usize| t.get(4 * r + col).copied().unwrap_or(0);
        let (a, b, cc, d) = (at(0), at(1), at(2), at(3));
        for (r, v) in [
            a + b + cc + d,
            a + b - cc - d,
            a - b - cc + d,
            a - b + cc - d,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(out) = f.get_mut(4 * r + col) {
                *out = v;
            }
        }
    }
}

/// [`chroma_dc_of`] at 8 bits.
#[cfg(test)]
pub(crate) fn chroma_dc(c: &mut [i32; 4], scale: i32, qp: u8) {
    chroma_dc_of::<u8>(c, scale, qp);
}

/// The inverse transform of a 4:2:0 chroma component's DC coefficients and their scaling
/// (8.5.11): `c` the four blocks' DC terms in raster order, `scale` `LevelScale4x4(QPC % 6,
/// 0, 0)`.
pub(crate) fn chroma_dc_of<S: Sample>(c: &mut [i32; 4], scale: i32, qp: u8) {
    let [a, b, cc, d] = c.map(i64::from);
    let f = [
        a + b + cc + d,
        a - b + cc - d,
        a + b - cc - d,
        a - b - cc + d,
    ];
    let shift = u32::from(qp / 6);
    for (v, f) in c.iter_mut().zip(f) {
        *v = clamp::<S>(((f * i64::from(scale)) << shift) >> 5);
    }
}

/// One row or column of the 4x4 inverse transform (8.5.12.2).
#[inline]
fn idct4(d: [i32; 4]) -> [i32; 4] {
    let [d0, d1, d2, d3] = d;
    let e0 = d0 + d2;
    let e1 = d0 - d2;
    let e2 = (d1 >> 1) - d3;
    let e3 = d1 + (d3 >> 1);
    [e0 + e3, e1 + e2, e1 - e2, e0 - e3]
}

/// The inverse transform of the scaled 4x4 block `d`, rows then columns, each result rounded
/// (8.5.12.2): what is added to the prediction.
pub(crate) fn idct4_block(d: &[i32; 16]) -> [[i32; 4]; 4] {
    let mut f = [[0i32; 4]; 4];
    for (row, out) in d.as_chunks::<4>().0.iter().zip(f.iter_mut()) {
        *out = idct4(*row);
    }
    let mut r = [[0i32; 4]; 4];
    for x in 0..4 {
        let column = idct4(f.map(|row| row.get(x).copied().unwrap_or(0)));
        for (y, v) in column.into_iter().enumerate() {
            if let Some(cell) = r.get_mut(y).and_then(|row| row.get_mut(x)) {
                *cell = (v + 32) >> 6;
            }
        }
    }
    r
}

/// Adds the inverse transform of the scaled 4x4 block `d` to the 4x4 samples of `plane` at
/// `offset` with rows `stride` apart, clipped to the samples' bits (8.5.12.2 and 8.5.14), with vector
/// instructions where the processor has them ([`crate::simd::idct4_add`]).
pub(crate) fn add_4x4<S: Kernels>(d: &[i32; 16], plane: &mut [S], offset: usize, stride: usize) {
    let mut px = [[S::default(); 4]; 4];
    for (y, row) in px.iter_mut().enumerate() {
        let at = offset + y * stride;
        let Some(run) = plane.get(at..).and_then(<[S]>::first_chunk::<4>) else {
            return;
        };
        *row = *run;
    }
    let out = S::idct4_add(d, &px);
    for (y, row) in out.iter().enumerate() {
        let at = offset + y * stride;
        if let Some(run) = plane.get_mut(at..).and_then(<[S]>::first_chunk_mut::<4>) {
            *run = *row;
        }
    }
}

/// Adds a 4x4 block that is its DC term alone: every sample `(dc + 32) >> 6`.
pub(crate) fn add_dc_4x4<S: Sample>(dc: i32, plane: &mut [S], offset: usize, stride: usize) {
    let v = (dc + 32) >> 6;
    add_rows(&[[v; 4]; 4], plane, offset, stride);
}

/// Adds the residual rows `r` to the samples at `offset`, clipped to their bits.
fn add_rows<S: Sample, const N: usize>(
    r: &[[i32; N]; N],
    plane: &mut [S],
    offset: usize,
    stride: usize,
) {
    for (y, row) in r.iter().enumerate() {
        let start = offset + y * stride;
        let Some(samples) = plane.get_mut(start..start + N) else {
            return;
        };
        for (s, &v) in samples.iter_mut().zip(row) {
            *s = S::clip(s.int() + v);
        }
    }
}

/// One row or column of the 8x8 inverse transform (8.5.13.2).
#[inline]
fn idct8(d: [i32; 8]) -> [i32; 8] {
    let [d0, d1, d2, d3, d4, d5, d6, d7] = d;
    let a0 = d0 + d4;
    let a4 = d0 - d4;
    let a2 = (d2 >> 1) - d6;
    let a6 = d2 + (d6 >> 1);
    let b0 = a0 + a6;
    let b2 = a4 + a2;
    let b4 = a4 - a2;
    let b6 = a0 - a6;
    let a1 = -d3 + d5 - d7 - (d7 >> 1);
    let a3 = d1 + d7 - d3 - (d3 >> 1);
    let a5 = -d1 + d7 + d5 + (d5 >> 1);
    let a7 = d3 + d5 + d1 + (d1 >> 1);
    let b1 = a1 + (a7 >> 2);
    let b7 = a7 - (a1 >> 2);
    let b3 = a3 + (a5 >> 2);
    let b5 = (a3 >> 2) - a5;
    [
        b0 + b7,
        b2 + b5,
        b4 + b3,
        b6 + b1,
        b6 - b1,
        b4 - b3,
        b2 - b5,
        b0 - b7,
    ]
}

/// The inverse transform of the scaled 8x8 block `d`, rows then columns, each result rounded
/// (8.5.13.2): what is added to the prediction.
pub(crate) fn idct8_block(d: &[i32; 64]) -> [[i32; 8]; 8] {
    let mut f = [[0i32; 8]; 8];
    for (row, out) in d.as_chunks::<8>().0.iter().zip(f.iter_mut()) {
        *out = idct8(*row);
    }
    let mut r = [[0i32; 8]; 8];
    for x in 0..8 {
        let column = idct8(f.map(|row| row.get(x).copied().unwrap_or(0)));
        for (y, v) in column.into_iter().enumerate() {
            if let Some(cell) = r.get_mut(y).and_then(|row| row.get_mut(x)) {
                *cell = (v + 32) >> 6;
            }
        }
    }
    r
}

/// Adds the inverse transform of the scaled 8x8 block `d` to the samples at `offset`, clipped
/// to the samples' bits (8.5.13.2 and 8.5.14), with vector instructions where the processor has them
/// ([`crate::simd::idct8_add`]).
pub(crate) fn add_8x8<S: Kernels>(d: &[i32; 64], plane: &mut [S], offset: usize, stride: usize) {
    let mut px = [[S::default(); 8]; 8];
    for (y, row) in px.iter_mut().enumerate() {
        let at = offset + y * stride;
        let Some(run) = plane.get(at..).and_then(<[S]>::first_chunk::<8>) else {
            return;
        };
        *row = *run;
    }
    let out = S::idct8_add(d, &px);
    for (y, row) in out.iter().enumerate() {
        let at = offset + y * stride;
        if let Some(run) = plane.get_mut(at..).and_then(<[S]>::first_chunk_mut::<8>) {
            *run = *row;
        }
    }
}

#[cfg(test)]
mod tests;
