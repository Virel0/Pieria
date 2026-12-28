//! The CDEF filter with the secondary taps of direction 0 alone, sixteen bytes of a row at a
//! time with NEON ([`super::super::cdef::cross_bytes`]).

use std::arch::aarch64::{
    uint8x16_t, vaddq_s8, vaddq_u8, vdupq_n_s8, vdupq_n_u8, vextq_s8, vgetq_lane_u64, vld1q_u8,
    vreinterpretq_u8_s8, vreinterpretq_u64_u8, vrshrq_n_s8, vsraq_n_s8, vsubq_s8,
};

use super::super::cdef::{Out, ROWS, Taps, Window};
use super::cdef::{constrained_bytes, fading};

/// Sixteen samples of a row of a window, with the two before them and the two after.
type Wide = [u8; 20];

/// The sixteen samples from sample `from` of `row`, 4 at most.
#[inline]
#[target_feature(enable = "neon")]
fn sixteen(row: &Wide, from: usize) -> uint8x16_t {
    let from: Option<&[u8; 16]> = row.get(from..).and_then(|row| row.first_chunk());
    match from {
        // SAFETY: the array holds the 16 bytes read.
        Some(from) => unsafe { vld1q_u8(from.as_ptr()) },
        None => vdupq_n_u8(0),
    }
}

/// [`super::super::cdef::cross_bytes`] with NEON, for taps that are those of direction 0 and a
/// strength of 4 at most: the eight differences a sample takes are 4 at most each, so their
/// sum by the weights is 48 at most and stays in a byte.
#[inline(never)]
#[target_feature(enable = "neon")]
pub(in super::super) fn cross(
    window: &Window<u8>,
    marks: u8,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let by = fading(sec);
    // Of each row, the differences of its last sixteen samples from those one and two after
    // them, and whether they are those of the sixteen before.
    let mut carried = [[vdupq_n_s8(0); 2]; 8];
    let mut fresh = false;
    for pair in 0..4 {
        let both = marks >> (2 * pair) & 3;
        if both == 0 {
            fresh = false;
            continue;
        }
        let mut rows = [&[0; 20]; ROWS];
        for (to, row) in rows.iter_mut().zip(window) {
            let wide: Option<&Wide> = row.get(16 * pair..).and_then(|row| row.first_chunk());
            let Some(wide) = wide else { return };
            *to = wide;
        }
        let [far_above, above, first, second, ..] = rows;
        let (mut x, mut below) = (sixteen(first, 2), sixteen(second, 2));
        // The differences from the samples above, which are those samples' from these, the
        // other way up.
        let mut up = constrained_bytes(x, sixteen(above, 2), by);
        let mut up_far = [
            constrained_bytes(x, sixteen(far_above, 2), by),
            constrained_bytes(below, sixteen(above, 2), by),
        ];
        let three = rows.windows(3).skip(2).zip(&mut carried);
        for (r, (three, carried)) in three.enumerate() {
            let [row, _, far_row] = three else { break };
            let far = sixteen(far_row, 2);
            let (down, down_far) = (
                constrained_bytes(below, x, by),
                constrained_bytes(far, x, by),
            );
            let after = constrained_bytes(sixteen(row, 3), x, by);
            let after_far = constrained_bytes(sixteen(row, 4), x, by);
            let (before, before_far) = if fresh {
                let [was, was_far] = *carried;
                (
                    vextq_s8::<15>(was, after),
                    vextq_s8::<14>(was_far, after_far),
                )
            } else {
                (
                    constrained_bytes(x, sixteen(row, 1), by),
                    constrained_bytes(x, sixteen(row, 0), by),
                )
            };
            *carried = [after, after_far];
            let near = vaddq_s8(vsubq_s8(down, up), vsubq_s8(after, before));
            let further = vaddq_s8(
                vsubq_s8(down_far, up_far[0]),
                vsubq_s8(after_far, before_far),
            );
            let sum = vaddq_s8(vaddq_s8(near, near), further);
            // `( 8 + sum - ( sum < 0 ) ) >> 4`.
            let moved = vrshrq_n_s8::<4>(vsraq_n_s8::<7>(sum, sum));
            let filtered = vreinterpretq_u64_u8(vaddq_u8(x, vreinterpretq_u8_s8(moved)));
            if both & 1 != 0 {
                out.put_at(r, 16 * pair, vgetq_lane_u64::<0>(filtered).to_le_bytes());
            }
            if both & 2 != 0 {
                let last = vgetq_lane_u64::<1>(filtered);
                out.put_at(r, 16 * pair + 8, last.to_le_bytes());
            }
            (up, up_far) = (down, [up_far[1], down_far]);
            (x, below) = (below, far);
        }
        fresh = true;
    }
}
