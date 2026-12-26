//! Residuals added to, and weighted predictions written as, samples above 8 bits.

use super::ops::{
    V, add_signed, add_wide, idct4, idct8, load, load4, low64, max, min, narrow, products,
    sar_wide, splat, splat_wide, store,
};
use crate::sample::{Deep, Sample};
use crate::simd::block::rows_of;
use crate::simd::weighted::{Mix, put_mixed_twin_of};
use crate::simd::window::Window;

/// Signed lanes clipped to the samples' bits.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn clip<const B: u32>(v: V) -> V {
    max(min(v, splat(Deep::<B>::MAX as u16)), splat(0))
}

/// [`Kernels::idct4_add`](crate::sample::Kernels::idct4_add) in vectors: the bytes' transform,
/// its residual kept within 16 bits and added with saturation, two rows to a vector. A
/// residual past 16 bits stays past the samples' range whatever is added to it.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn idct4_add<const B: u32>(d: &[i32; 16], px: &[[Deep<B>; 4]; 4]) -> [[Deep<B>; 4]; 4] {
    let [r0, r1, r2, r3] = idct4(d);
    let [p0, p1, p2, p3] = px;
    let two = |r, a, b| store::<B>(clip::<B>(add_signed(r, low64(load4(a), load4(b)))));
    let (upper, lower) = (two(narrow(r0, r1), p0, p1), two(narrow(r2, r3), p2, p3));
    let mut out = [[Deep(0); 4]; 4];
    let rows = upper.as_chunks().0.iter().chain(lower.as_chunks().0);
    for (o, row) in out.iter_mut().zip(rows) {
        *o = *row;
    }
    out
}

/// [`Kernels::idct8_add`](crate::sample::Kernels::idct8_add) in vectors, as [`idct4_add`].
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn idct8_add<const B: u32>(d: &[i32; 64], px: &[[Deep<B>; 8]; 8]) -> [[Deep<B>; 8]; 8] {
    let (left, right) = idct8::<B>(d);
    let mut out = [[Deep(0); 8]; 8];
    for (((o, p), l), r) in out.iter_mut().zip(px).zip(left).zip(right) {
        *o = store(clip::<B>(add_signed(narrow(l, r), load(p))));
    }
    out
}

/// The first `W` samples of `row`, 8 at most, from its sample `at`, zeros after them.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn some<const B: u32, const W: usize>(row: &[Deep<B>], at: usize) -> V {
    let row = row.get(at..).unwrap_or_default();
    if W >= 8 {
        return row.first_chunk::<8>().map_or(splat(0), |s| load(s));
    }
    if W == 4 {
        return row.first_chunk::<4>().map_or(splat(0), |s| load4(s));
    }
    let mut part = [Deep(0); 4];
    for (d, &s) in part.iter_mut().zip(row).take(W) {
        *d = s;
    }
    load4(&part)
}

/// [`Kernels::put_mixed`](crate::sample::Kernels::put_mixed) in vectors: each prediction's
/// samples by its weight in 32 bits, the rounding, the shift and the offset as the formulas have
/// them, then clipped.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn put_mixed<const B: u32, const W: usize, const P: usize>(
    plane: &mut [Deep<B>],
    (first, stride): (usize, usize),
    (p0, p1): (&[Deep<B>], &[Deep<B>]),
    m: &Mix,
) {
    let (rows, window) = (
        rows_of::<_, W, P>(p0).zip(rows_of::<_, W, P>(p1)),
        Window::<W, W, _>::new(plane, first, stride),
    );
    let (Some((rows0, rows1)), Some(mut to)) = (rows, window) else {
        return put_mixed_twin_of::<_, W, P>(plane, first, stride, (p0, p1), m);
    };
    let (round, offset) = (splat_wide(m.round), splat_wide(m.offset));
    let shift = m.shift as i32;
    let mix = |a: V, b: V| {
        let [low, high] = products(a, b, m.w);
        let scaled = |v| add_wide(sar_wide(add_wide(v, round), shift), offset);
        store::<B>(clip::<B>(narrow(scaled(low), scaled(high))))
    };
    for (i, (r0, r1)) in rows0.iter().zip(rows1).enumerate() {
        let new = mix(some::<B, W>(r0, 0), some::<B, W>(r1, 0));
        if W == 16 {
            to.put(i, 0, new);
            to.put(i, 8, mix(some::<B, W>(r0, 8), some::<B, W>(r1, 8)));
        } else if let Some(samples) = new.first_chunk::<W>() {
            to.put(i, 0, *samples);
        }
    }
}
