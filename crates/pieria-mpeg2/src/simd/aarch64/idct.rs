//! The inverse DCT added to its prediction (`crate::simd::idct_add`) with NEON.
//!
//! Each sum takes its twin's single-precision operations in its twin's order. The integers
//! are then narrowed to 16 bits with saturation and added to the prediction with saturation,
//! where the twin saturates them to [-256, 255] first: a sum outside that range saturates the
//! sample to 0 or 255 either way, as the prediction is 0 to 255.

use std::arch::aarch64::{
    float32x4_t, int16x8_t, vabdq_f32, vaddq_f32, vcombine_s16, vcreate_u8, vcvtnq_s32_f32,
    vcvtq_f32_s32, vdupq_n_f32, vdupq_n_s16, vextq_f32, vget_lane_u64, vld1q_f32, vld1q_s32,
    vmaxq_f32, vmaxvq_f32, vmovl_u8, vmulq_laneq_f32, vmulq_n_f32, vqaddq_s16, vqmovn_s32,
    vqmovun_s16, vreinterpret_u64_u8, vreinterpretq_s16_u16, vrev64q_f32, vrndnq_f32, vsubq_f32,
};

use crate::block::Block;
use crate::idct::{self, BASIS, CORNER, K};
use crate::simd::{Dest, Way, way};

/// Four floats of `v`: its first four, or for `half` 1 its last four.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[f32; 8], half: usize) -> float32x4_t {
    let (low, high) = v.split_at(4);
    let q = if half == 0 { low } else { high };
    match q.first_chunk::<4>() {
        // SAFETY: reads 4 floats from an array of 4.
        Some(q) => unsafe { vld1q_f32(q.as_ptr()) },
        None => vdupq_n_f32(0.0),
    }
}

/// `crate::idct::row` for one row of coefficients: the sums of x = 0 to 3 and 4 to 7.
#[inline]
#[target_feature(enable = "neon")]
fn row(coefs: &[i32; 8], k: &[float32x4_t; 8]) -> [float32x4_t; 2] {
    let (first, second) = coefs.split_at(4);
    // SAFETY: each load reads 4 numbers from a half of an array of 8.
    let (low, high) = unsafe { (vld1q_s32(first.as_ptr()), vld1q_s32(second.as_ptr())) };
    let (low, high) = (vcvtq_f32_s32(low), vcvtq_f32_s32(high));
    let [k0, k1, k2, k3, k4, k5, k6, k7] = *k;
    let even = vmulq_laneq_f32::<0>(k0, low);
    let even = vaddq_f32(even, vmulq_laneq_f32::<2>(k2, low));
    let even = vaddq_f32(even, vmulq_laneq_f32::<0>(k4, high));
    let even = vaddq_f32(even, vmulq_laneq_f32::<2>(k6, high));
    let odd = vmulq_laneq_f32::<1>(k1, low);
    let odd = vaddq_f32(odd, vmulq_laneq_f32::<3>(k3, low));
    let odd = vaddq_f32(odd, vmulq_laneq_f32::<1>(k5, high));
    let odd = vaddq_f32(odd, vmulq_laneq_f32::<3>(k7, high));
    let back = vrev64q_f32(vsubq_f32(even, odd));
    [vaddq_f32(even, odd), vextq_f32::<2>(back, back)]
}

/// `crate::idct::columns` for four of the eight lanes, `t` the first pass's rows there.
#[inline]
#[target_feature(enable = "neon")]
fn columns(t: &[float32x4_t; 8]) -> [float32x4_t; 8] {
    let k = |v: usize, y: usize| K.get(v).and_then(|r| r.get(y)).copied().unwrap_or(0.0);
    let [t0, t1, t2, t3, t4, t5, t6, t7] = *t;
    let (p0, p4) = (vmulq_n_f32(t0, k(0, 0)), vmulq_n_f32(t4, k(0, 0)));
    let (ee0, ee1) = (vaddq_f32(p0, p4), vsubq_f32(p0, p4));
    let eo0 = vaddq_f32(vmulq_n_f32(t2, k(2, 0)), vmulq_n_f32(t6, k(2, 1)));
    let eo1 = vsubq_f32(vmulq_n_f32(t2, k(2, 1)), vmulq_n_f32(t6, k(2, 0)));
    let [e0, e1, e2, e3] = [
        vaddq_f32(ee0, eo0),
        vaddq_f32(ee1, eo1),
        vsubq_f32(ee1, eo1),
        vsubq_f32(ee0, eo0),
    ];
    let [o0, o1, o2, o3]: [float32x4_t; 4] = std::array::from_fn(|y| {
        let o = vmulq_n_f32(t1, k(1, y));
        let o = vaddq_f32(o, vmulq_n_f32(t3, k(3, y)));
        let o = vaddq_f32(o, vmulq_n_f32(t5, k(5, y)));
        vaddq_f32(o, vmulq_n_f32(t7, k(7, y)))
    });
    [
        vaddq_f32(e0, o0),
        vaddq_f32(e1, o1),
        vaddq_f32(e2, o2),
        vaddq_f32(e3, o3),
        vsubq_f32(e3, o3),
        vsubq_f32(e2, o2),
        vsubq_f32(e1, o1),
        vsubq_f32(e0, o0),
    ]
}

/// What rounding sums gives: lines of 16-bit integers, saturated, and the largest distance of
/// a sum from its integer.
struct Rounded {
    lines: [int16x8_t; 8],
    far: f32,
}

/// `crate::idct`'s rounding of the eight lines of sums `low` (x = 0 to 3) and `high` (4 to 7).
#[inline]
#[target_feature(enable = "neon")]
fn round(low: &[float32x4_t; 8], high: &[float32x4_t; 8]) -> Rounded {
    let zero = vdupq_n_f32(0.0);
    let mut far = zero;
    // FRINTN and FCVTNS round to the nearest integer, halves to even, as adding and taking away
    // `MAGIC` does for sums this size.
    let mut one = |s: float32x4_t| {
        far = vmaxq_f32(far, vabdq_f32(s, vrndnq_f32(s)));
        vqmovn_s32(vcvtnq_s32_f32(s))
    };
    let lines = std::array::from_fn(|y| {
        let l = one(low.get(y).copied().unwrap_or(zero));
        let h = one(high.get(y).copied().unwrap_or(zero));
        vcombine_s16(l, h)
    });
    Rounded {
        lines,
        far: vmaxvq_f32(far),
    }
}

/// The sums of a block of nothing but its DC term `f` and `corner` at (7, 7), as
/// `crate::idct::dc_and_corner` makes them.
#[inline]
#[target_feature(enable = "neon")]
fn corner(f: i32, corner: i32) -> [[float32x4_t; 8]; 2] {
    let base = vdupq_n_f32(f as f32 * 0.125);
    let c = corner as f32;
    let half = |h: usize| {
        std::array::from_fn(|y| {
            let k = load(CORNER.get(y).unwrap_or(&[0.0; 8]), h);
            vaddq_f32(base, vmulq_n_f32(k, c))
        })
    };
    [half(0), half(1)]
}

/// The sums of any block, as `crate::idct::general` makes them.
#[inline]
#[target_feature(enable = "neon")]
fn general(block: &[i32; 64], rows: u8) -> [[float32x4_t; 8]; 2] {
    let k = K.map(|r| load(&r, 0));
    let zero = vdupq_n_f32(0.0);
    let mut low = [zero; 8];
    let mut high = [zero; 8];
    for ((coefs, (l, h)), v) in block
        .as_chunks::<8>()
        .0
        .iter()
        .zip(low.iter_mut().zip(high.iter_mut()))
        .zip(0..8)
    {
        if rows & (1 << v) != 0 {
            [*l, *h] = row(coefs, &k);
        }
    }
    [columns(&low), columns(&high)]
}

/// The sums of a block of a few coefficients, as `crate::idct::sparse` makes them.
#[inline]
#[target_feature(enable = "neon")]
fn sparse(block: &Block) -> [[float32x4_t; 8]; 2] {
    let zero = vdupq_n_f32(0.0);
    let mut sums = [[zero; 8]; 2];
    let list = block.list.get(..block.count).unwrap_or_default();
    for (i, &at) in list.iter().enumerate() {
        let at = usize::from(at);
        let c = block.f.get(at).copied().unwrap_or(0) as f32;
        let basis = BASIS.get(at).map_or(&[][..], |b| b.as_chunks::<8>().0);
        for (h, half) in sums.iter_mut().enumerate() {
            for (s, b) in half.iter_mut().zip(basis) {
                let term = vmulq_n_f32(load(b, h), c);
                *s = if i == 0 { term } else { vaddq_f32(*s, term) };
            }
        }
    }
    sums
}

/// Adds `lines` to the prediction in `dest`, or puts them there for an intra block.
#[inline]
#[target_feature(enable = "neon")]
fn write(lines: &[int16x8_t; 8], dest: &mut Dest<'_>) {
    for (j, &line) in lines.iter().enumerate() {
        let at = dest.offset + j * dest.stride;
        let Some(out) = dest
            .data
            .get_mut(at..at + 8)
            .and_then(|o| <&mut [u8; 8]>::try_from(o).ok())
        else {
            return;
        };
        let sum = if dest.intra {
            line
        } else {
            let p = vmovl_u8(vcreate_u8(u64::from_le_bytes(*out)));
            vqaddq_s16(vreinterpretq_s16_u16(p), line)
        };
        *out = vget_lane_u64::<0>(vreinterpret_u64_u8(vqmovun_s16(sum))).to_le_bytes();
    }
}

#[target_feature(enable = "neon")]
pub(super) fn idct_add_neon(block: &Block, dest: &mut Dest<'_>) -> bool {
    let margin = idct::margin(block.sum);
    let [low, high] = match way(block) {
        Way::Corner(f, 0) => {
            let v = vdupq_n_s16(idct::dc(f).clamp(-256, 255) as i16);
            write(&[v; 8], dest);
            return true;
        }
        Way::Corner(f, c) => corner(f, c),
        Way::Sparse => sparse(block),
        Way::General => general(&block.f, block.rows),
    };
    let r = round(&low, &high);
    if r.far >= 0.5 - margin {
        return false;
    }
    write(&r.lines, dest);
    true
}
