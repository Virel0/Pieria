//! Inter prediction's interpolation with NEON ([`crate::simd`] says how each is exact).

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, uint8x8_t, uint8x16_t, vaddl_u8, vcombine_u8, vcombine_u16,
    vdup_n_u8, vdupq_n_s16, vext_u8, vget_high_s16, vget_high_u8, vget_lane_u16, vget_lane_u32,
    vget_low_s16, vget_low_u8, vld1q_u8, vmlal_n_s16, vmlal_u8, vmlaq_n_s16, vmlsl_n_s16,
    vmlsq_n_s16, vmovl_s16, vmull_u8, vqmovn_u16, vqrshrun_n_s16, vqrshrun_n_s32,
    vreinterpret_u16_u8, vreinterpret_u32_u8, vreinterpretq_s16_u16, vrhaddq_u8, vrshrn_n_u16,
    vst1_u8, vst1q_u8,
};

use crate::mc::interp::{ROWS, Src};

/// [`crate::simd::luma_horizontal`] on aarch64.
pub(in crate::simd) fn luma_horizontal(
    src: Src<'_>,
    r0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    // SAFETY: the function needs NEON, which `has_neon` said the processor has before the
    // caller came here.
    unsafe { luma_horizontal_neon(src, r0, wh, out) }
}

/// [`crate::simd::luma_vertical`] on aarch64.
pub(in crate::simd) fn luma_vertical(
    src: Src<'_>,
    c0: usize,
    wh: (usize, usize),
    out: &mut [u8; 256],
) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { luma_vertical_neon(src, c0, wh, out) }
}

/// [`crate::simd::luma_centre`] on aarch64.
pub(in crate::simd) fn luma_centre(src: Src<'_>, wh: (usize, usize), out: &mut [u8; 256]) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { luma_centre_neon(src, wh, out) }
}

/// [`crate::simd::average`] on aarch64.
pub(in crate::simd) fn average(out: &mut [u8; 256], other: &[u8; 256], wh: (usize, usize)) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { average_neon(out, other, wh) }
}

/// [`crate::simd::chroma_bilinear`] on aarch64.
pub(in crate::simd) fn chroma_bilinear(
    src: Src<'_>,
    weights: [u16; 4],
    wh: (usize, usize),
    out: &mut [u8; 64],
) {
    // SAFETY: as for `luma_horizontal`.
    unsafe { chroma_bilinear_neon(src, weights, wh, out) }
}

/// The 16 bytes of `bytes` from `at`, zeros past its end: a filter's last row in a reference
/// plane may need fewer than 16 at the plane's end.
#[inline]
#[target_feature(enable = "neon")]
fn load16(bytes: &[u8], at: usize) -> uint8x16_t {
    let tail = bytes.get(at..).unwrap_or_default();
    let mut part = [0u8; 16];
    let b = match tail.first_chunk::<16>() {
        Some(b) => b,
        None => {
            let n = tail.len().min(16);
            if let (Some(d), Some(s)) = (part.get_mut(..n), tail.get(..n)) {
                d.copy_from_slice(s);
            }
            &part
        }
    };
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { vld1q_u8(b.as_ptr()) }
}

/// Stores the first `w` bytes of the 8 in `v` (8, 4 or 2) at the start of `row`.
#[inline]
#[target_feature(enable = "neon")]
fn store8(row: &mut [u8], v: uint8x8_t, w: usize) {
    if w >= 8 {
        if let Some(d) = row.first_chunk_mut::<8>() {
            // SAFETY: the store writes the 8 bytes of an array of 8.
            unsafe { vst1_u8(d.as_mut_ptr(), v) };
        }
    } else if w == 4 {
        if let Some(d) = row.first_chunk_mut::<4>() {
            *d = vget_lane_u32::<0>(vreinterpret_u32_u8(v)).to_le_bytes();
        }
    } else if let Some(d) = row.first_chunk_mut::<2>() {
        *d = vget_lane_u16::<0>(vreinterpret_u16_u8(v)).to_le_bytes();
    }
}

/// Stores the first `w` bytes of `v` (16, 8 or 4) at the start of `row`.
#[inline]
#[target_feature(enable = "neon")]
fn store(row: &mut [u8], v: uint8x16_t, w: usize) {
    if w >= 16 {
        if let Some(d) = row.first_chunk_mut::<16>() {
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe { vst1q_u8(d.as_mut_ptr(), v) };
        }
    } else {
        store8(row, vget_low_u8(v), w);
    }
}

/// The 6-tap sums (8-241) `a - 5b + 20c + 20d - 5e + f` of six vectors of 8 bytes, in 16-bit
/// lanes, which they fit: `a + f` widened, then `20 (c + d)` added and `5 (b + e)` taken.
#[inline]
#[target_feature(enable = "neon")]
fn sum6(v: [uint8x8_t; 6]) -> int16x8_t {
    let [a, b, c, d, e, f] = v;
    let s = |x, y| vreinterpretq_s16_u16(vaddl_u8(x, y));
    vmlsq_n_s16(vmlaq_n_s16(s(a, f), s(c, d), 20), s(b, e), 5)
}

/// The 6-tap sums along a row of the 8 samples from the low 13 bytes of `v`.
#[inline]
#[target_feature(enable = "neon")]
fn row_sums(v: uint8x16_t) -> int16x8_t {
    let (lo, hi) = (vget_low_u8(v), vget_high_u8(v));
    sum6([
        lo,
        vext_u8::<1>(lo, hi),
        vext_u8::<2>(lo, hi),
        vext_u8::<3>(lo, hi),
        vext_u8::<4>(lo, hi),
        vext_u8::<5>(lo, hi),
    ])
}

/// [`luma_horizontal`] with NEON: 8 samples of a row from 16 bytes, twice for 16, each sum
/// narrowed by a rounding, saturating shift by 5: the twin's `(sum + 16) >> 5` clipped.
#[inline]
#[target_feature(enable = "neon")]
fn luma_horizontal_neon(src: Src<'_>, r0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let at = src.at(r0 + y, 0);
        let low = vqrshrun_n_s16::<5>(row_sums(load16(src.data, at)));
        if w >= 16 {
            let high = vqrshrun_n_s16::<5>(row_sums(load16(src.data, at + 8)));
            store(o, vcombine_u8(low, high), w);
        } else {
            store8(o, low, w);
        }
    }
}

/// [`luma_vertical`] with NEON: each half of 16 samples of six rows summed down.
#[inline]
#[target_feature(enable = "neon")]
fn luma_vertical_neon(src: Src<'_>, c0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let rows: [uint8x16_t; 6] = std::array::from_fn(|k| load16(src.data, src.at(y + k, c0)));
        let low = vqrshrun_n_s16::<5>(sum6(rows.map(|r| vget_low_u8(r))));
        if w >= 16 {
            let high = vqrshrun_n_s16::<5>(sum6(rows.map(|r| vget_high_u8(r))));
            store(o, vcombine_u8(low, high), w);
        } else {
            store8(o, low, w);
        }
    }
}

/// The centre samples (8-245) of 8 lanes from six rows of 16-bit sums: the sums down them in
/// 32 bits, then `(sum + 512) >> 10` by a rounding, saturating narrowing shift to 16 bits
/// unsigned, and a saturating narrowing to 8: the twin's result clipped to 0 to 255.
#[inline]
#[target_feature(enable = "neon")]
fn centre8(s: [int16x8_t; 6]) -> uint8x8_t {
    let low = vqrshrun_n_s32::<10>(sum6_wide(s.map(|v| vget_low_s16(v))));
    let high = vqrshrun_n_s32::<10>(sum6_wide(s.map(|v| vget_high_s16(v))));
    vqmovn_u16(vcombine_u16(low, high))
}

/// The 6-tap sums of six vectors of 16-bit sums, in 32-bit lanes.
#[inline]
#[target_feature(enable = "neon")]
fn sum6_wide(s: [int16x4_t; 6]) -> int32x4_t {
    let [a, b, c, d, e, f] = s;
    let mut sum = vmovl_s16(a);
    sum = vmlal_n_s16(sum, f, 1);
    sum = vmlsl_n_s16(sum, b, 5);
    sum = vmlsl_n_s16(sum, e, 5);
    sum = vmlal_n_s16(sum, c, 20);
    vmlal_n_s16(sum, d, 20)
}

/// [`luma_centre`] with NEON: the row sums of every row of `src`, then the sums down them.
#[inline]
#[target_feature(enable = "neon")]
fn luma_centre_neon(src: Src<'_>, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let zero16 = vdupq_n_s16(0);
    let mut low = [zero16; ROWS];
    let mut high = [zero16; ROWS];
    for (r, (l, hi)) in low.iter_mut().zip(high.iter_mut()).take(h + 5).enumerate() {
        *l = row_sums(load16(src.data, src.at(r, 0)));
        if w >= 16 {
            *hi = row_sums(load16(src.data, src.at(r, 8)));
        }
    }
    let six = |sums: &[int16x8_t; ROWS], y: usize| -> [int16x8_t; 6] {
        std::array::from_fn(|k| sums.get(y + k).copied().unwrap_or(zero16))
    };
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let l = centre8(six(&low, y));
        if w >= 16 {
            store(o, vcombine_u8(l, centre8(six(&high, y))), w);
        } else {
            store8(o, l, w);
        }
    }
}

/// [`average`] with NEON: rounding halving adds of bytes.
#[inline]
#[target_feature(enable = "neon")]
fn average_neon(out: &mut [u8; 256], other: &[u8; 256], (w, h): (usize, usize)) {
    for (o, p) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<16>().0)
        .take(h)
    {
        let v = vrhaddq_u8(load16(o, 0), load16(p, 0));
        store(o, v, w);
    }
}

/// [`chroma_bilinear`] with NEON: each corner's 8 samples multiplied by its weight into 16-bit
/// lanes and summed, which fit, then narrowed by a rounding shift by 6: `(sum + 32) >> 6`.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_bilinear_neon(
    src: Src<'_>,
    weights: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    // Each weight is at most 64.
    let [wa, wb, wc, wd] = weights.map(|x| vdup_n_u8(x as u8));
    let corners = |v: uint8x16_t| {
        (
            vget_low_u8(v),
            vext_u8::<1>(vget_low_u8(v), vget_high_u8(v)),
        )
    };
    for (r, o) in out.as_chunks_mut::<8>().0.iter_mut().take(h).enumerate() {
        let (a, b) = corners(load16(src.data, src.at(r, 0)));
        let (c, d) = corners(load16(src.data, src.at(r + 1, 0)));
        let sum = vmlal_u8(vmlal_u8(vmlal_u8(vmull_u8(a, wa), b, wb), c, wc), d, wd);
        store8(o, vrshrn_n_u16::<6>(sum), w);
    }
}
