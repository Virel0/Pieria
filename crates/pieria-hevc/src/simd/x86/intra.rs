//! Intra prediction with SSE4.1 ([`crate::simd`] says how it is exact), in 16-bit lanes.

use std::arch::x86_64::{
    _mm_add_epi16, _mm_mullo_epi16, _mm_set1_epi16, _mm_setzero_si128, _mm_srai_epi16,
    _mm_sub_epi16,
};

use super::{first, load, narrow, narrow_four, put_columns, turned_four};
use crate::inter::put::Target;
use crate::plane::{Sample, lines_mut};

/// [`crate::simd::angular`] with SSE4.1: tiles of eight lines and columns, turned where the
/// block's are swapped, or one of four, each written where it goes.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn angular<S: Sample, const N: usize>(
    refs: &[u16; 97],
    angle: i32,
    swapped: bool,
    to: Target<'_, S>,
) {
    let row = |y: usize, x: usize| {
        let along = (y as i32 + 1) * angle;
        let from = (N as i32 + 1 + (along >> 5)) as usize + x;
        let a = load(&first::<u16, 8>(refs, from).map(|v| v as i16));
        let fact = (along & 31) as i16;
        if fact == 0 {
            return a;
        }
        let b = load(&first::<u16, 8>(refs, from + 1).map(|v| v as i16));
        // (32 - f) * a + f * b is 32 * a and f * (b - a), at most 31 * 1023 either way.
        let more = _mm_mullo_epi16(_mm_sub_epi16(b, a), _mm_set1_epi16(fact));
        let more = _mm_srai_epi16::<5>(_mm_add_epi16(more, _mm_set1_epi16(16)));
        _mm_add_epi16(a, more)
    };
    let zero = _mm_setzero_si128();
    if N == 4 {
        let mut tile = [zero; 4];
        for (y, v) in tile.iter_mut().enumerate() {
            *v = row(y, 0);
        }
        if swapped {
            tile = turned_four(tile);
        }
        for (line, v) in lines_mut(to.data, to.at, to.stride, 4).zip(tile) {
            if let Some(line) = line.first_chunk_mut() {
                narrow_four(v, line);
            }
        }
        return;
    }
    for y in (0..N).step_by(8) {
        for x in (0..N).step_by(8) {
            let mut tile = [zero; 8];
            for (i, v) in tile.iter_mut().enumerate() {
                *v = row(y + i, x);
            }
            let [down, across] = if swapped { [x, y] } else { [y, x] };
            let at = to.at + down * to.stride + across;
            let lines = lines_mut(to.data, at, to.stride, 8);
            let lines = lines.filter_map(|l| l.first_chunk_mut::<8>());
            if swapped {
                put_columns(&tile, lines);
            } else {
                for (to, v) in lines.zip(tile) {
                    narrow(v, to);
                }
            }
        }
    }
}
