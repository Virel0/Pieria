//! Inter prediction's interpolation with NEON ([`crate::simd`] says how each is exact).

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, uint8x8_t, uint8x16_t, vaddl_u8, vcombine_u16, vext_u8,
    vget_high_s16, vget_high_u8, vget_lane_u16, vget_lane_u32, vget_low_s16, vget_low_u8, vld1q_u8,
    vmlal_n_s16, vmlaq_n_s16, vmlsl_n_s16, vmlsq_n_s16, vmovl_s16, vqmovn_u16, vqrshrun_n_s32,
    vreinterpret_u16_u8, vreinterpret_u32_u8, vreinterpretq_s16_u16, vrhaddq_u8, vst1_u8, vst1q_u8,
};

use super::rows::{centre_rows, chroma_rows, horizontal_rows, vertical_rows};
use crate::mc::interp::Src;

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

/// The first 16 bytes of `bytes`, zeros past its end: a filter's last row in a reference
/// plane may need fewer than 16 at the plane's end.
#[inline]
#[target_feature(enable = "neon")]
fn load16(bytes: &[u8]) -> uint8x16_t {
    let mut part = [0u8; 16];
    let b = match bytes.first_chunk::<16>() {
        Some(b) => b,
        None => {
            for (d, &s) in part.iter_mut().zip(bytes) {
                *d = s;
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
pub(super) fn sum6(v: [uint8x8_t; 6]) -> int16x8_t {
    let [a, b, c, d, e, f] = v;
    let s = |x, y| vreinterpretq_s16_u16(vaddl_u8(x, y));
    vmlsq_n_s16(vmlaq_n_s16(s(a, f), s(c, d), 20), s(b, e), 5)
}

/// The 6-tap sums along a row of the 8 samples from the low 13 bytes of `v`.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn row_sums(v: uint8x16_t) -> int16x8_t {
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

/// A row's first 16 bytes and, where `wide`, the 16 from byte 8.
#[inline]
#[target_feature(enable = "neon")]
fn pair(row: &[u8], wide: bool) -> [uint8x16_t; 2] {
    let first = load16(row);
    if wide {
        [first, load16(row.get(8..).unwrap_or_default())]
    } else {
        [first, first]
    }
}

/// [`luma_horizontal`] with NEON: 8 samples of a row from 16 bytes, twice for 16.
#[inline]
#[target_feature(enable = "neon")]
fn luma_horizontal_neon(src: Src<'_>, r0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let mut lines = src.lines(r0, 0);
    let rows = out.as_chunks_mut::<16>().0;
    let wide = w >= 16;
    horizontal_rows(
        h.min(rows.len()),
        wide,
        |_| pair(lines.row(), wide),
        |y, v| {
            if let Some(o) = rows.get_mut(y) {
                store(o, v, w);
            }
        },
    );
}

/// [`luma_vertical`] with NEON: each half of 16 samples of six rows summed down.
#[inline]
#[target_feature(enable = "neon")]
fn luma_vertical_neon(src: Src<'_>, c0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let mut lines = src.lines(0, c0);
    let rows = out.as_chunks_mut::<16>().0;
    vertical_rows(
        h.min(rows.len()),
        w >= 16,
        |_| load16(lines.row()),
        |y, v| {
            if let Some(o) = rows.get_mut(y) {
                store(o, v, w);
            }
        },
    );
}

/// The centre samples (8-245) of 8 lanes from six rows of 16-bit sums: the sums down them in
/// 32 bits, then `(sum + 512) >> 10` by a rounding, saturating narrowing shift to 16 bits
/// unsigned, and a saturating narrowing to 8: the twin's result clipped to 0 to 255.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn centre8(s: [int16x8_t; 6]) -> uint8x8_t {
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

/// [`luma_centre`] with NEON: the row sums of each row of `src`, and the sums down six of
/// them.
#[inline]
#[target_feature(enable = "neon")]
fn luma_centre_neon(src: Src<'_>, (w, h): (usize, usize), out: &mut [u8; 256]) {
    let mut lines = src.lines(0, 0);
    let rows = out.as_chunks_mut::<16>().0;
    let wide = w >= 16;
    centre_rows(
        h.min(rows.len()),
        wide,
        |_| pair(lines.row(), wide),
        |y, v| {
            if let Some(o) = rows.get_mut(y) {
                store(o, v, w);
            }
        },
    );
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
        let v = vrhaddq_u8(load16(o), load16(p));
        store(o, v, w);
    }
}

/// [`chroma_bilinear`] with NEON: each row's corners weighted and summed.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_bilinear_neon(
    src: Src<'_>,
    weights: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    let mut lines = src.lines(0, 0);
    let rows = out.as_chunks_mut::<8>().0;
    chroma_rows(
        h.min(rows.len()),
        weights,
        |_| load16(lines.row()),
        |y, v| {
            if let Some(o) = rows.get_mut(y) {
                store8(o, vget_low_u8(v), w);
            }
        },
    );
}
