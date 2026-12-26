//! Inter prediction's interpolation of samples above 8 bits (8.4.2.2), 8 to a vector.
//!
//! The 6-tap filter's sums (8-241) at 10 bits go from -10,230 to 42,966: a span 16 bits hold,
//! though neither signed nor unsigned numbers of 16 bits do. They are worked going round, and a
//! number added that puts the least at 0 or above ([`half_samples`]) or the middle at 0
//! ([`luma_centre`]) before anything looks at their size.

use super::ops::{
    V, Wide, add, add_wide, load, max, min, narrow, products, sar_wide, shl, shr, splat,
    splat_wide, store, sub, times,
};
use crate::mc::interp::Src;
use crate::sample::{Deep, Sample};

/// What centres the 6-tap sums of samples of 9 or 10 bits on 0: they lie within 26,598 of it.
const MIDDLE: i16 = 16_368;

/// The first `N` samples of `row`, or those it has and zeros in `part`: a filter's last row may
/// end with the plane, and a block narrower than a vector asks for fewer.
#[inline(always)]
fn reach<'a, const B: u32, const N: usize>(
    row: &'a [Deep<B>],
    part: &'a mut [Deep<B>; N],
) -> &'a [Deep<B>; N] {
    if let Some(all) = row.first_chunk::<N>() {
        return all;
    }
    for (d, &s) in part.iter_mut().zip(row) {
        *d = s;
    }
    part
}

/// The 8 samples of `row` from its sample `at`.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn from<const B: u32, const N: usize>(row: &[Deep<B>; N], at: usize) -> V {
    match row.get(at..).and_then(<[Deep<B>]>::first_chunk::<8>) {
        Some(eight) => load(eight),
        None => splat(0),
    }
}

/// Writes the first `w` of the lanes of `v`, 8 at most, over `out`'s from its sample `at`.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn put<const B: u32>(out: &mut [Deep<B>], at: usize, v: V, w: usize) {
    let new = store::<B>(v);
    let out = out.get_mut(at..).unwrap_or_default();
    if w >= 8 {
        if let Some(d) = out.first_chunk_mut::<8>() {
            *d = new;
        }
    } else if w == 4 {
        if let (Some(d), Some(s)) = (out.first_chunk_mut::<4>(), new.first_chunk()) {
            *d = *s;
        }
    } else if let (Some(d), Some(s)) = (out.first_chunk_mut::<2>(), new.first_chunk()) {
        *d = *s;
    }
}

/// The 6-tap sums (8-241) `a - 5b + 20c + 20d - 5e + f` of each lane, going round.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn sum6([a, b, c, d, e, f]: [V; 6]) -> V {
    let by5 = sub(shl::<2>(add(c, d)), add(b, e));
    add(add(a, f), add(shl::<2>(by5), by5))
}

/// Half samples from their 6-tap sums (8-243): `(sum + 16) >> 5`, clipped. 320 * 32 more keeps
/// every sum above 0, and is 320 too much once shifted.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn half_samples<const B: u32>(sums: V) -> V {
    let up = shr::<5>(add(sums, splat(320 * 32 + 16)));
    clip::<B>(sub(up, splat(320)))
}

/// Signed lanes clipped to the samples' bits.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn clip<const B: u32>(v: V) -> V {
    max(min(v, splat(Deep::<B>::MAX as u16)), splat(0))
}

/// The 6-tap sums along `row` of its first 8 samples and, where `wide`, of the 8 after.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn row_sums<const B: u32>(row: &[Deep<B>], wide: bool) -> [V; 2] {
    if wide {
        let mut part = [Deep(0); 21];
        let r = reach(row, &mut part);
        let sums = |k| {
            sum6([
                from(r, k),
                from(r, k + 1),
                from(r, k + 2),
                from(r, k + 3),
                from(r, k + 4),
                from(r, k + 5),
            ])
        };
        [sums(0), sums(8)]
    } else {
        let mut part = [Deep(0); 13];
        let r = reach(row, &mut part);
        let sums = sum6([
            from(r, 0),
            from(r, 1),
            from(r, 2),
            from(r, 3),
            from(r, 4),
            from(r, 5),
        ]);
        [sums, sums]
    }
}

/// [`Kernels::luma_horizontal`](crate::sample::Kernels::luma_horizontal) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn luma_horizontal<const B: u32>(
    src: Src<'_, Deep<B>>,
    r0: usize,
    (w, h): (usize, usize),
    out: &mut [Deep<B>; 256],
) {
    let mut lines = src.lines(r0, 0);
    let wide = w >= 16;
    for o in out.as_chunks_mut::<16>().0.iter_mut().take(h) {
        let [low, high] = row_sums(lines.row(), wide);
        put(o, 0, half_samples::<B>(low), w);
        if wide {
            put(o, 8, half_samples::<B>(high), 8);
        }
    }
}

/// The first 16 samples of `row`, or 8 twice where not `wide`.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn pair<const B: u32>(row: &[Deep<B>], wide: bool) -> [V; 2] {
    if wide {
        let mut part = [Deep(0); 16];
        let r = reach(row, &mut part);
        [from(r, 0), from(r, 8)]
    } else {
        let mut part = [Deep(0); 8];
        let v = from(reach(row, &mut part), 0);
        [v, v]
    }
}

/// [`Kernels::luma_vertical`](crate::sample::Kernels::luma_vertical) in vectors: five of the six
/// rows a row's sums take are the row above's, kept from one to the next.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn luma_vertical<const B: u32>(
    src: Src<'_, Deep<B>>,
    c0: usize,
    (w, h): (usize, usize),
    out: &mut [Deep<B>; 256],
) {
    let mut lines = src.lines(0, c0);
    let wide = w >= 16;
    let [mut b, mut c, mut d, mut e, mut f] = [[splat(0); 2]; 5];
    for held in [&mut b, &mut c, &mut d, &mut e, &mut f] {
        *held = pair(lines.row(), wide);
    }
    for o in out.as_chunks_mut::<16>().0.iter_mut().take(h) {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = pair(lines.row(), wide);
        let sums = sum6([a[0], b[0], c[0], d[0], e[0], f[0]]);
        put(o, 0, half_samples::<B>(sums), w);
        if wide {
            let sums = sum6([a[1], b[1], c[1], d[1], e[1], f[1]]);
            put(o, 8, half_samples::<B>(sums), 8);
        }
    }
}

/// The centre samples (8-245) of 8 lanes from six rows of 6-tap sums less [`MIDDLE`]: the sums
/// down them in 32 bits, `MIDDLE` put back 32 times, which is what the weights come to, then
/// `(sum + 512) >> 10` clipped.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn centre<const B: u32>([a, b, c, d, e, f]: [V; 6]) -> V {
    let back = splat_wide(32 * i32::from(MIDDLE) + 512);
    let outer = products(a, f, [1, 1]);
    let next = products(b, e, [-5, -5]);
    let inner = products(c, d, [20, 20]);
    let sum = |a: Wide, b: Wide, c: Wide| sar_wide(add_wide(add_wide(a, b), add_wide(c, back)), 10);
    clip::<B>(narrow(
        sum(outer[0], next[0], inner[0]),
        sum(outer[1], next[1], inner[1]),
    ))
}

/// [`Kernels::luma_centre`](crate::sample::Kernels::luma_centre) in vectors.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn luma_centre<const B: u32>(
    src: Src<'_, Deep<B>>,
    (w, h): (usize, usize),
    out: &mut [Deep<B>; 256],
) {
    let mut lines = src.lines(0, 0);
    let wide = w >= 16;
    let middle = splat(MIDDLE as u16);
    let [mut b, mut c, mut d, mut e, mut f] = [[splat(0); 2]; 5];
    for held in [&mut b, &mut c, &mut d, &mut e, &mut f] {
        let [low, high] = row_sums(lines.row(), wide);
        *held = [sub(low, middle), sub(high, middle)];
    }
    for o in out.as_chunks_mut::<16>().0.iter_mut().take(h) {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        let [low, high] = row_sums(lines.row(), wide);
        f = [sub(low, middle), sub(high, middle)];
        put(o, 0, centre::<B>([a[0], b[0], c[0], d[0], e[0], f[0]]), w);
        if wide {
            put(o, 8, centre::<B>([a[1], b[1], c[1], d[1], e[1], f[1]]), 8);
        }
    }
}

/// A row's 8 samples and the 8 a column on: the two corners a chroma sample's row gives.
#[inline]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
fn corners<const B: u32>(row: &[Deep<B>]) -> [V; 2] {
    let mut part = [Deep(0); 9];
    let r = reach(row, &mut part);
    [from(r, 0), from(r, 1)]
}

/// [`Kernels::chroma_bilinear`](crate::sample::Kernels::chroma_bilinear) in vectors: the weights
/// come to 64, so the sums (64 times 1,023 at most, plus 32) fit 16 bits unsigned. A row's lower
/// corners are the next row's upper ones, kept; where their weights are both 0, as at a
/// vector with no vertical fraction, they are left out.
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse2"))]
pub(super) fn chroma_bilinear<const B: u32>(
    src: Src<'_, Deep<B>>,
    [wa, wb, wc, wd]: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [Deep<B>; 64],
) {
    let round = splat(32);
    let mut lines = src.lines(0, 0);
    let rows = out.as_chunks_mut::<8>().0.iter_mut().take(h);
    if wc == 0 && wd == 0 {
        for o in rows {
            let [a, b] = corners(lines.row());
            let sum = add(times(a, wa), times(b, wb));
            put(o, 0, shr::<6>(add(sum, round)), w);
        }
        return;
    }
    let [mut c, mut d] = corners(lines.row());
    for o in rows {
        let [a, b] = [c, d];
        [c, d] = corners(lines.row());
        let upper = add(times(a, wa), times(b, wb));
        let lower = add(times(c, wc), times(d, wd));
        put(o, 0, shr::<6>(add(add(upper, lower), round)), w);
    }
}
