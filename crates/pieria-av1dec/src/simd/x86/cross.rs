//! The CDEF filter with the secondary taps of direction 0 alone, sixteen bytes of a row at a
//! time with SSE4.1 ([`super::super::cdef::cross_bytes`]).

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_alignr_epi8, _mm_and_si128, _mm_cmpgt_epi8, _mm_cvtsi128_si64,
    _mm_extract_epi64, _mm_loadu_si128, _mm_set1_epi8, _mm_setzero_si128, _mm_srli_epi16,
    _mm_sub_epi8,
};

use super::super::cdef::{Out, ROWS, Taps, Window};
use super::cdef::{constrained_bytes, fading};

/// Sixteen samples of a row of a window, with the two before them and the two after.
type Wide = [u8; 20];

/// The sixteen samples from sample `from` of `row`, 4 at most.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sixteen(row: &Wide, from: usize) -> __m128i {
    let from: Option<&[u8; 16]> = row.get(from..).and_then(|row| row.first_chunk());
    match from {
        // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
        Some(from) => unsafe { _mm_loadu_si128(from.as_ptr().cast()) },
        None => _mm_setzero_si128(),
    }
}

/// [`super::super::cdef::cross_bytes`] with SSE4.1, for taps that are those of direction 0 and
/// a strength of 4 at most: the eight differences a sample takes are 4 at most each, so their
/// sum by the weights is 48 at most and stays in a byte.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn cross(
    window: &Window<u8>,
    marks: u8,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let by = fading(sec);
    // Of each row, the differences of its last sixteen samples from those one and two after
    // them, and whether they are those of the sixteen before.
    let mut carried = [[_mm_setzero_si128(); 2]; 8];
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
                    _mm_alignr_epi8::<15>(after, was),
                    _mm_alignr_epi8::<14>(after_far, was_far),
                )
            } else {
                (
                    constrained_bytes(x, sixteen(row, 1), by),
                    constrained_bytes(x, sixteen(row, 0), by),
                )
            };
            *carried = [after, after_far];
            let near = _mm_add_epi8(_mm_sub_epi8(down, up), _mm_sub_epi8(after, before));
            let further = _mm_add_epi8(
                _mm_sub_epi8(down_far, up_far[0]),
                _mm_sub_epi8(after_far, before_far),
            );
            let sum = _mm_add_epi8(_mm_add_epi8(near, near), further);
            // `( 8 + sum - ( sum < 0 ) ) >> 4`, as a byte that is 4 more: 64 are added
            // before the shift, which has no sign.
            let less = _mm_cmpgt_epi8(_mm_setzero_si128(), sum);
            let moved = _mm_add_epi8(_mm_add_epi8(sum, less), _mm_set1_epi8(72));
            let moved = _mm_and_si128(_mm_srli_epi16::<4>(moved), _mm_set1_epi8(15));
            // 4 less again, and 128 more than the window holds.
            let filtered = _mm_add_epi8(_mm_add_epi8(x, moved), _mm_set1_epi8(124));
            if both & 1 != 0 {
                out.put_at(r, 16 * pair, _mm_cvtsi128_si64(filtered).to_le_bytes());
            }
            if both & 2 != 0 {
                let last = _mm_extract_epi64::<1>(filtered);
                out.put_at(r, 16 * pair + 8, last.to_le_bytes());
            }
            (up, up_far) = (down, [up_far[1], down_far]);
            (x, below) = (below, far);
        }
        fresh = true;
    }
}
