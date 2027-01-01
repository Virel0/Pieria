//! [`crate::simd::three`] with NEON, sixteen bytes at a time.

use std::arch::aarch64::{
    uint8x16_t, vabdq_u8, vaddlvq_u16, vcombine_u8, vdup_n_u8, vdupq_n_u8, vdupq_n_u16, vld1_u8,
    vld1q_u8, vpadalq_u8, vrhaddq_u8,
};

use crate::simd::three::Rows;

/// How many rows' differences sixteen-bit lanes hold: each takes two of 255 at most for each
/// sixteen bytes of a row, up to four of them.
const HELD: usize = 32;

/// The three sums of `rows`, whose blocks are 8 or a multiple of 16 bytes wide, 64 at most.
#[inline]
pub(in crate::simd) fn three<const N: usize>(rows: &Rows<'_, N>) -> [u64; 3] {
    neon!(summed(rows))
}

/// Eight bytes of `v` from `at` on in the low half of a register, zeros above, or sixteen
/// where a row has as many.
#[inline]
#[target_feature(enable = "neon")]
fn load<const N: usize>(v: &[u8; N], at: usize) -> uint8x16_t {
    if let (8, Some(v)) = (N, v.first_chunk::<8>()) {
        // SAFETY: the array holds the 8 bytes read.
        return unsafe { vcombine_u8(vld1_u8(v.as_ptr()), vdup_n_u8(0)) };
    }
    match v.as_chunks::<16>().0.get(at) {
        // SAFETY: the array holds the 16 bytes read.
        Some(v) => unsafe { vld1q_u8(v.as_ptr()) },
        None => vdupq_n_u8(0),
    }
}

/// [`three`] with NEON.
#[target_feature(enable = "neon")]
fn summed<const N: usize>((block, [first, second]): &Rows<'_, N>) -> [u64; 3] {
    let mut total = [0u64; 3];
    for from in (0..N).step_by(HELD) {
        let mut sums = [vdupq_n_u16(0); 3];
        for i in from..(from + HELD).min(N) {
            let s = block.row(i);
            let ([a, b], [c, d]) = (
                first.each_ref().map(|side| side.row(i)),
                second.each_ref().map(|side| side.row(i)),
            );
            for k in 0..N.div_ceil(16) {
                let one = vrhaddq_u8(load(a, k), load(b, k));
                let other = vrhaddq_u8(load(c, k), load(d, k));
                let s = load(s, k);
                let [x, y, z] = &mut sums;
                *x = vpadalq_u8(*x, vabdq_u8(s, one));
                *y = vpadalq_u8(*y, vabdq_u8(s, other));
                *z = vpadalq_u8(*z, vabdq_u8(s, vrhaddq_u8(one, other)));
            }
        }
        for (total, sum) in total.iter_mut().zip(sums) {
            *total += u64::from(vaddlvq_u16(sum));
        }
    }
    total
}
