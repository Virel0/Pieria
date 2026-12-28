//! The interpolation filters' sums for samples of 8 bits with SSE4.1: sixteen places at
//! once, two taps at a time, the samples of both interleaved and multiplied by the pair of
//! taps (`inter/taps.rs` has the arithmetic and its twin). The products of a pair fit 16
//! bits with their sign, which a test checks of every filter; the sums of pairs wrap as the
//! arithmetic wants.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_loadl_epi64, _mm_loadu_si128, _mm_maddubs_epi16, _mm_packus_epi16,
    _mm_set1_epi16, _mm_srli_epi16, _mm_storel_epi64, _mm_storeu_si128, _mm_subs_epu16,
    _mm_unpackhi_epi8, _mm_unpacklo_epi8,
};

use crate::inter::taps::{Block, START, plain, plain_row};

#[inline]
#[target_feature(enable = "sse4.1")]
fn load16(from: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load8(from: &[u8; 8]) -> __m128i {
    // SAFETY: the array holds the 8 bytes read, and the load needs no alignment.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

/// A pair of taps in each 16 bits, the first in the low byte.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(first: i16, second: i16) -> __m128i {
    _mm_set1_epi16(((second as u16) << 8 | (first as u16 & 0xFF)) as i16)
}

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte. Two registers of eight sums give sixteen samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn finish(low: __m128i, high: __m128i) -> __m128i {
    let one = |sums| _mm_subs_epu16(_mm_srli_epi16::<7>(sums), _mm_set1_epi16(128));
    _mm_packus_epi16(one(low), one(high))
}

/// [`crate::simd::eight_tap`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(crate) fn run(block: Block<'_, u8>) {
    let [w, h] = block.size;
    let t = block.taps;
    // A whole sample's filter has a tap of 128, which is no byte with a sign.
    if t.iter().any(|tap| !(-128..128).contains(tap)) {
        return plain(block);
    }
    let pairs = [
        pair(t[0], t[1]),
        pair(t[2], t[3]),
        pair(t[4], t[5]),
        pair(t[6], t[7]),
    ];
    let used = [
        t[0] | t[1] != 0,
        t[2] | t[3] != 0,
        t[4] | t[5] != 0,
        t[6] | t[7] != 0,
    ];
    for (y, out) in block
        .out
        .chunks_mut(block.out_stride.max(1))
        .take(h)
        .enumerate()
    {
        let row = block.src.get(y * block.src_stride..).unwrap_or_default();
        let Some(out) = out.get_mut(..w) else {
            return;
        };
        let mut x = 0;
        while let Some(to) = out.get_mut(x..).and_then(|o| o.first_chunk_mut::<16>()) {
            let start = _mm_set1_epi16(START as i16);
            let (mut low, mut high) = (start, start);
            let mut whole = true;
            for (k, (&taps, &used)) in pairs.iter().zip(&used).enumerate() {
                let at = |tap: usize| {
                    let from = row.get(x + (2 * k + tap) * block.step..);
                    from.and_then(|r| r.first_chunk::<16>())
                };
                let (Some(a), Some(b)) = (at(0), at(1)) else {
                    whole = false;
                    break;
                };
                if used {
                    let (a, b) = (load16(a), load16(b));
                    low = _mm_add_epi16(low, _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), taps));
                    high = _mm_add_epi16(high, _mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), taps));
                }
            }
            if !whole {
                break;
            }
            // SAFETY: the array holds the 16 bytes written, and the store needs no
            // alignment.
            unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), finish(low, high)) };
            x += 16;
        }
        while x < w {
            let mut sums = _mm_set1_epi16(START as i16);
            let mut whole = true;
            for (k, (&taps, &used)) in pairs.iter().zip(&used).enumerate() {
                let at = |tap: usize| {
                    let from = row.get(x + (2 * k + tap) * block.step..);
                    from.and_then(|r| r.first_chunk::<8>())
                };
                let (Some(a), Some(b)) = (at(0), at(1)) else {
                    whole = false;
                    break;
                };
                if used {
                    let both = _mm_unpacklo_epi8(load8(a), load8(b));
                    sums = _mm_add_epi16(sums, _mm_maddubs_epi16(both, taps));
                }
            }
            let Some(to) = out.get_mut(x..) else {
                return;
            };
            if !whole {
                // The row ends within the eight samples: one place at a time.
                plain_row(row.get(x..).unwrap_or_default(), block.step, block.taps, to);
                break;
            }
            let mut made = [0u8; 8];
            // SAFETY: the array holds the 8 bytes written, and the store needs no
            // alignment.
            unsafe { _mm_storel_epi64(made.as_mut_ptr().cast(), finish(sums, sums)) };
            to.iter_mut().zip(made).for_each(|(to, s)| *to = s);
            x += 8;
        }
    }
}
