//! Inter prediction's interpolation with NEON, a row at a time from wherever the rows come
//! and to wherever they go: each filter's arithmetic once ([`crate::simd`] says how each is
//! exact), run from a prediction's source to a prediction by [`super::mc`], and from a window
//! of the reference plane to a window of the picture's by the functions here, with nothing
//! asked of either plane's length row after row.

use std::arch::aarch64::{
    int16x8_t, uint8x16_t, vcombine_u8, vcreate_u8, vdup_n_u8, vdupq_n_s16, vdupq_n_u8, vext_u8,
    vget_high_u8, vget_lane_u16, vget_lane_u32, vget_low_u8, vld1q_u8, vmlal_u8, vmull_u8,
    vqrshrun_n_s16, vreinterpret_u16_u8, vreinterpret_u32_u8, vrhaddq_u8, vrshrn_n_u16, vst1_u8,
    vst1q_u8,
};

use super::mc::{centre8, row_sums, sum6};
use crate::simd::window::Window;

/// The half samples `b` (8-241, 8-243) of `h` rows: `row` gives a row's 16 bytes from the
/// sample two before the block's first and, where `wide`, the 16 from eight on (anything
/// otherwise); `put` takes each row's 16 samples, of which a block 8 or 4 wide uses the first.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn horizontal_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> [uint8x16_t; 2],
    mut put: impl FnMut(usize, uint8x16_t),
) {
    for y in 0..h {
        let [first, after] = row(y);
        let low = vqrshrun_n_s16::<5>(row_sums(first));
        let high = if wide {
            vqrshrun_n_s16::<5>(row_sums(after))
        } else {
            low
        };
        put(y, vcombine_u8(low, high));
    }
}

/// The half samples `h` (8-242, 8-244) of `h` rows: `row` gives the 16 samples of each of the
/// `h + 5` rows from two above the block; each half of the six rows summed down. Five of the
/// six are the row above's, kept from one row to the next.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn vertical_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> uint8x16_t,
    mut put: impl FnMut(usize, uint8x16_t),
) {
    let [mut b, mut c, mut d, mut e, mut f] = [vdupq_n_u8(0); 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = row(i);
    }
    for y in 0..h {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = row(y + 5);
        let rows = [a, b, c, d, e, f];
        let low = vqrshrun_n_s16::<5>(sum6(rows.map(|r| vget_low_u8(r))));
        let high = if wide {
            vqrshrun_n_s16::<5>(sum6(rows.map(|r| vget_high_u8(r))))
        } else {
            low
        };
        put(y, vcombine_u8(low, high));
    }
}

/// The centre half samples `j` (8-245) of `h` rows: `row` gives each of the `h + 5` rows as
/// [`horizontal_rows`] takes one; the row sums of each, and the sums down six of them, five
/// of which are the row above's, kept from one row to the next.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn centre_rows(
    h: usize,
    wide: bool,
    mut row: impl FnMut(usize) -> [uint8x16_t; 2],
    mut put: impl FnMut(usize, uint8x16_t),
) {
    let mut sums = |i: usize| -> [int16x8_t; 2] {
        let [first, after] = row(i);
        let low = row_sums(first);
        if wide {
            [low, row_sums(after)]
        } else {
            [low, low]
        }
    };
    let z = [vdupq_n_s16(0); 2];
    let [mut b, mut c, mut d, mut e, mut f] = [z; 5];
    for (i, held) in [&mut b, &mut c, &mut d, &mut e, &mut f]
        .into_iter()
        .enumerate()
    {
        *held = sums(i);
    }
    for y in 0..h {
        let a = b;
        [b, c, d, e] = [c, d, e, f];
        f = sums(y + 5);
        let [[al, ah], [bl, bh], [cl, ch], [dl, dh], [el, eh], [fl, fh]] = [a, b, c, d, e, f];
        let l = centre8([al, bl, cl, dl, el, fl]);
        let hi = if wide {
            centre8([ah, bh, ch, dh, eh, fh])
        } else {
            l
        };
        put(y, vcombine_u8(l, hi));
    }
}

/// The chroma samples (8-266) of `h` rows with the bilinear filter's `weights`: `row` gives
/// the first 9 samples at least of each of the `h + 1` rows (of `h`, where the lower corners'
/// weights are both 0). Each corner's 8 samples are multiplied by its weight into 16-bit lanes
/// and summed, which fit, then narrowed by a rounding shift by 6: `(sum + 32) >> 6`. A row's
/// lower corners are the next row's upper ones, kept; and where the lower corners' weights
/// are both 0, as at a vector with no vertical fraction, their products are left out, being
/// 0, and their row is not asked for. `put` takes the 8 samples twice over.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn chroma_rows(
    h: usize,
    weights: [u16; 4],
    mut row: impl FnMut(usize) -> uint8x16_t,
    mut put: impl FnMut(usize, uint8x16_t),
) {
    // Each weight is at most 64.
    let [wa, wb, wc, wd] = weights.map(|x| vdup_n_u8(x as u8));
    let corners = |v: uint8x16_t| {
        [
            vget_low_u8(v),
            vext_u8::<1>(vget_low_u8(v), vget_high_u8(v)),
        ]
    };
    if weights[2] == 0 && weights[3] == 0 {
        for y in 0..h {
            let [a, b] = corners(row(y));
            let v = vrshrn_n_u16::<6>(vmlal_u8(vmull_u8(a, wa), b, wb));
            put(y, vcombine_u8(v, v));
        }
        return;
    }
    let [mut c, mut d] = corners(row(0));
    for y in 0..h {
        let [a, b] = [c, d];
        [c, d] = corners(row(y + 1));
        let sum = vmlal_u8(vmlal_u8(vmlal_u8(vmull_u8(a, wa), b, wb), c, wc), d, wd);
        let v = vrshrn_n_u16::<6>(sum);
        put(y, vcombine_u8(v, v));
    }
}

/// `M` bytes (16, 8 or 4, as the callers have them) in a register's first lanes, zeros in
/// the rest: one load of that many bytes.
#[inline]
#[target_feature(enable = "neon")]
fn lanes<const M: usize>(bytes: [u8; M]) -> uint8x16_t {
    if let Some(b) = bytes.first_chunk::<16>() {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        unsafe { vld1q_u8(b.as_ptr()) }
    } else if let Some(b) = bytes.first_chunk::<8>() {
        vcombine_u8(vcreate_u8(u64::from_le_bytes(*b)), vdup_n_u8(0))
    } else {
        let mut four = [0u8; 4];
        for (d, s) in four.iter_mut().zip(bytes) {
            *d = s;
        }
        let low = vcreate_u8(u64::from(u32::from_le_bytes(four)));
        vcombine_u8(low, vdup_n_u8(0))
    }
}

/// Writes the first `W` lanes of `v` (16, 8, 4 or 2) over row `y` of `to`, or where `mean`
/// their means, rounded up, with the samples there: one store of that many bytes.
#[inline]
#[target_feature(enable = "neon")]
fn deliver<const W: usize>(to: &mut Window<'_, W, W>, y: usize, v: uint8x16_t, mean: bool) {
    let v = if mean {
        vrhaddq_u8(v, lanes(to.row(y)))
    } else {
        v
    };
    match W {
        16 => {
            let mut all = [0u8; 16];
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe { vst1q_u8(all.as_mut_ptr(), v) };
            to.put(y, 0, all);
        }
        8 => {
            let mut half = [0u8; 8];
            // SAFETY: the store writes the 8 bytes of an array of 8.
            unsafe { vst1_u8(half.as_mut_ptr(), vget_low_u8(v)) };
            to.put(y, 0, half);
        }
        4 => {
            let low = vget_lane_u32::<0>(vreinterpret_u32_u8(vget_low_u8(v)));
            to.put(y, 0, low.to_le_bytes());
        }
        _ => {
            let low = vget_lane_u16::<0>(vreinterpret_u16_u8(vget_low_u8(v)));
            to.put(y, 0, low.to_le_bytes());
        }
    }
}

/// A row of `from` as [`horizontal_rows`] takes one: its first 16 bytes and, for a block 16
/// wide, the 16 from byte 8.
#[inline]
#[target_feature(enable = "neon")]
fn pair<const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    i: usize,
    wide: bool,
) -> [uint8x16_t; 2] {
    let first = lanes(from.part::<16>(i, 0));
    if wide {
        [first, lanes(from.part::<16>(i, 8))]
    } else {
        [first, first]
    }
}

/// [`crate::simd::luma_to`]'s half samples `b` on aarch64, of rows `r0..r0 + W` of `from`,
/// into `to`. The processor must have NEON.
#[inline(always)]
pub(in crate::simd) fn luma_h<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    r0: usize,
    mean: bool,
) {
    // SAFETY: the function needs NEON, which `has_neon` said the processor has before the
    // caller came here.
    unsafe { luma_h_neon(from, to, r0, mean) }
}

/// [`luma_h`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn luma_h_neon<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    r0: usize,
    mean: bool,
) {
    let wide = W >= 16;
    horizontal_rows(
        W,
        wide,
        |y| pair(from, r0 + y, wide),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::luma_to`]'s half samples `h` on aarch64, of columns `c0..c0 + W` of `from`,
/// into `to`. The processor must have NEON.
#[inline(always)]
pub(in crate::simd) fn luma_v<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    c0: usize,
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { luma_v_neon(from, to, c0, mean) }
}

/// [`luma_v`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn luma_v_neon<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    c0: usize,
    mean: bool,
) {
    vertical_rows(
        W,
        W >= 16,
        |i| lanes(from.part::<W>(i, c0)),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::luma_to`]'s centre half samples `j` on aarch64, into `to`. The processor
/// must have NEON.
#[inline(always)]
pub(in crate::simd) fn luma_c<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { luma_c_neon(from, to, mean) }
}

/// [`luma_c`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn luma_c_neon<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    mean: bool,
) {
    let wide = W >= 16;
    centre_rows(
        W,
        wide,
        |i| pair(from, i, wide),
        |y, v| deliver(to, y, v, mean),
    );
}

/// [`crate::simd::chroma_to`]'s samples on aarch64, with the bilinear filter's `weights`,
/// into `to`. The processor must have NEON.
#[inline(always)]
pub(in crate::simd) fn chroma<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    weights: [u16; 4],
    mean: bool,
) {
    // SAFETY: as for `luma_h`.
    unsafe { chroma_neon(from, to, weights, mean) }
}

/// [`chroma`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_neon<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    weights: [u16; 4],
    mean: bool,
) {
    chroma_rows(
        W,
        weights,
        |i| lanes(from.part::<RW>(i, 0)),
        |y, v| deliver(to, y, v, mean),
    );
}
