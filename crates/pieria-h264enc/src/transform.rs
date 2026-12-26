//! The transforms: the encoder's forward ones, and the decoder's inverse ones, which the
//! specification gives (ITU-T H.264, 8.5) and the forward ones undo. Blocks are held by rows.
//!
//! The specification leaves the forward transforms to the encoder. The ones here take a block's
//! inner products with the basis the inverse transform adds up, each scaled so as to stay in
//! whole numbers; what the scaling leaves is made up for in [`crate::quant`].

use crate::simd;

/// The 4x4 forward transform of the residual `r`: rows, then columns.
#[inline(always)]
pub(crate) fn forward_4x4(r: &[[i16; 4]; 4]) -> [i16; 16] {
    simd::forward_4x4(simd::level(), r)
}

/// [`forward_4x4`] in plain Rust.
pub(crate) fn forward_4x4_twin(r: &[[i16; 4]; 4]) -> [i16; 16] {
    let across = r.map(|[a, b, c, d]| {
        let (s0, s1, d0, d1) = (a + d, b + c, a - d, b - c);
        [s0 + s1, 2 * d0 + d1, s0 - s1, d0 - 2 * d1]
    });
    let [a, b, c, d] = across;
    let mut out = [[0i16; 4]; 4];
    let [o0, o1, o2, o3] = &mut out;
    let columns = a.iter().zip(&b).zip(&c).zip(&d);
    let outs = o0.iter_mut().zip(o1).zip(o2).zip(o3);
    for ((((&a, &b), &c), &d), (((o0, o1), o2), o3)) in columns.zip(outs) {
        let (s0, s1, d0, d1) = (a + d, b + c, a - d, b - c);
        (*o0, *o1, *o2, *o3) = (s0 + s1, 2 * d0 + d1, s0 - s1, d0 - 2 * d1);
    }
    flat(&out)
}

/// `rows` end to end.
fn flat<const W: usize, const H: usize, const N: usize>(rows: &[[i16; W]; H]) -> [i16; N] {
    let mut out = [0; N];
    for (into, from) in out.as_chunks_mut::<W>().0.iter_mut().zip(rows) {
        into.copy_from_slice(from);
    }
    out
}

/// One row or column of the 8x8 forward transform: the inner products with the basis of
/// 8.5.13.2, whose odd vectors are 12, 10, 6 and 3 eighths in turn.
#[inline(always)]
fn forward_8(v: [i16; 8]) -> [i16; 8] {
    let [a, b, c, d, e, f, g, h] = v;
    let (s0, s1, s2, s3) = (a + h, b + g, c + f, d + e);
    let (d0, d1, d2, d3) = (a - h, b - g, c - f, d - e);
    let (e0, e1, e2, e3) = (s0 + s3, s1 + s2, s0 - s3, s1 - s2);
    let o0 = d1 + d2 + (d0 + (d0 >> 1));
    let o1 = d0 - d3 - (d2 + (d2 >> 1));
    let o2 = d0 + d3 - (d1 + (d1 >> 1));
    let o3 = d1 - d2 + (d3 + (d3 >> 1));
    [
        e0 + e1,
        o0 + (o3 >> 2),
        e2 + (e3 >> 1),
        o1 + (o2 >> 2),
        e0 - e1,
        o2 - (o1 >> 2),
        (e2 >> 1) - e3,
        (o0 >> 2) - o3,
    ]
}

/// `rows` with rows and columns changed over.
#[inline(always)]
fn turned<T: Copy + Default, const N: usize>(rows: &[[T; N]; N]) -> [[T; N]; N] {
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            rows.get(x)
                .and_then(|r| r.get(y))
                .copied()
                .unwrap_or_default()
        })
    })
}

/// The 8x8 forward transform of the residual `r`.
#[inline(always)]
pub(crate) fn forward_8x8(r: &[[i16; 8]; 8]) -> [i16; 64] {
    simd::forward_8x8(simd::level(), r)
}

/// [`forward_8x8`] in plain Rust.
pub(crate) fn forward_8x8_twin(r: &[[i16; 8]; 8]) -> [i16; 64] {
    let once = turned(&r.map(forward_8));
    flat(&turned(&once.map(forward_8)))
}

/// `H c H` with H the 4x4 matrix of 8-320, its own inverse but for a factor of 16: the
/// transform of Intra_16x16's luma DC terms, both ways.
pub(crate) fn hadamard_4x4(c: &[i32; 16]) -> [i32; 16] {
    let line = |[a, b, c, d]: [i32; 4]| {
        let (s0, s1, d0, d1) = (a + b, c + d, a - b, c - d);
        [s0 + s1, s0 - s1, d0 - d1, d0 + d1]
    };
    let mut rows = [[0; 4]; 4];
    for (row, from) in rows.iter_mut().zip(c.as_chunks::<4>().0) {
        *row = line(*from);
    }
    let [a, b, c, d] = rows;
    let mut out = [0; 16];
    let [o0, o1, o2, o3] = out.as_chunks_mut::<4>().0 else {
        return out;
    };
    for ((((&a, &b), &c), &d), (((o0, o1), o2), o3)) in a
        .iter()
        .zip(&b)
        .zip(&c)
        .zip(&d)
        .zip(o0.iter_mut().zip(o1).zip(o2).zip(o3))
    {
        [*o0, *o1, *o2, *o3] = line([a, b, c, d]);
    }
    out
}

/// The transform of a chroma component's four DC terms in raster order, both ways (8.5.11.1).
pub(crate) fn hadamard_2x2([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    [a + b + c + d, a - b + c - d, a + b - c - d, a - b - c + d]
}

/// One row or column of the 4x4 inverse transform (8.5.12.2).
#[inline(always)]
pub(crate) fn inverse_4([d0, d1, d2, d3]: [i32; 4]) -> [i32; 4] {
    let (e0, e1) = (d0 + d2, d0 - d2);
    let (e2, e3) = ((d1 >> 1) - d3, d1 + (d3 >> 1));
    [e0 + e3, e1 + e2, e1 - e2, e0 - e3]
}

/// `prediction` with the inverse transform of the scaled 4x4 block `d` added, clipped to 8
/// bits (8.5.12.2 and 8.5.14).
pub(crate) fn add_4x4(d: &[i32; 16], prediction: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let mut rows = [[0; 4]; 4];
    for (row, from) in rows.iter_mut().zip(d.as_chunks::<4>().0) {
        *row = inverse_4(*from);
    }
    let [a, b, c, e] = rows;
    let mut sums = [[0; 4]; 4];
    let [s0, s1, s2, s3] = &mut sums;
    for ((((&a, &b), &c), &d), (((s0, s1), s2), s3)) in a
        .iter()
        .zip(&b)
        .zip(&c)
        .zip(&e)
        .zip(s0.iter_mut().zip(s1).zip(s2).zip(s3))
    {
        [*s0, *s1, *s2, *s3] = inverse_4([a, b, c, d]);
    }
    added(&sums, prediction)
}

/// `prediction` plus `(sums + 32) >> 6`, clipped to 8 bits.
#[inline(always)]
fn added<const N: usize>(sums: &[[i32; N]; N], prediction: &[[u8; N]; N]) -> [[u8; N]; N] {
    let mut out = *prediction;
    for (row, sums) in out.iter_mut().zip(sums) {
        for (s, &v) in row.iter_mut().zip(sums) {
            *s = (i32::from(*s) + ((v + 32) >> 6)).clamp(0, 255) as u8;
        }
    }
    out
}

/// One row or column of the 8x8 inverse transform (8.5.13.2).
#[inline(always)]
pub(crate) fn inverse_8([d0, d1, d2, d3, d4, d5, d6, d7]: [i32; 8]) -> [i32; 8] {
    let (a0, a4) = (d0 + d4, d0 - d4);
    let (a2, a6) = ((d2 >> 1) - d6, d2 + (d6 >> 1));
    let (b0, b2, b4, b6) = (a0 + a6, a4 + a2, a4 - a2, a0 - a6);
    let a1 = -d3 + d5 - d7 - (d7 >> 1);
    let a3 = d1 + d7 - d3 - (d3 >> 1);
    let a5 = -d1 + d7 + d5 + (d5 >> 1);
    let a7 = d3 + d5 + d1 + (d1 >> 1);
    let (b1, b7) = (a1 + (a7 >> 2), a7 - (a1 >> 2));
    let (b3, b5) = (a3 + (a5 >> 2), (a3 >> 2) - a5);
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

/// The largest magnitude among the scaled coefficients `d` of a block and what each dimension of
/// its inverse transform makes of them. What the transforms hold in between is at most 20 / 17
/// of it: in 8.5.13.2 `a7` is `(16 b7 + 4 b1) / 17`, and the others come out alike or smaller.
pub(crate) fn largest<const N: usize>(d: &[i32], one: fn([i32; N]) -> [i32; N]) -> i32 {
    let mut rows = [[0; N]; N];
    for (row, from) in rows.iter_mut().zip(d.as_chunks::<N>().0) {
        *row = one(*from);
    }
    let sums = turned(&rows).map(one);
    let all = d.iter().chain(rows.as_flattened());
    all.chain(sums.as_flattened())
        .fold(0, |most, v| most.max(v.abs()))
}

/// `prediction` with the inverse transform of the scaled 8x8 block `d` added, clipped to 8
/// bits (8.5.13.2 and 8.5.14).
pub(crate) fn add_8x8(d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let mut rows = [[0; 8]; 8];
    for (row, from) in rows.iter_mut().zip(d.as_chunks::<8>().0) {
        *row = inverse_8(*from);
    }
    let sums = turned(&turned(&rows).map(inverse_8));
    added(&sums, prediction)
}

#[cfg(test)]
mod tests;
