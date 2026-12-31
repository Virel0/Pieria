//! The two passes of the eight-tap filter for samples held in bytes
//! (`crate::simd::taps::bytes`): the first multiplies the bytes by halved taps in pairs,
//! the second is [`super::down_inner`]'s with its results narrowed to bytes.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_loadu_si128, _mm_maddubs_epi16, _mm_packus_epi16, _mm_set1_epi16,
    _mm_setr_epi8, _mm_shuffle_epi8, _mm_srai_epi16, _mm_storel_epi64,
};

use super::{Held, pairs, store_i16};
use crate::simd::taps::bytes::Source;

/// [`crate::simd::taps::bytes::along`] with SSE4.1, for a width of 4 or a multiple of 8;
/// with AVX2 where the processor has it, for a multiple of 16.
pub(in crate::simd) fn along_bytes_sse41(
    source: Source<'_>,
    size: (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    if size.0.is_multiple_of(16) && crate::simd::x86::wide() {
        return checked_wide!(super::wide::along(source, size, taps, out));
    }
    checked!(along_inner(source, size, taps, out));
}

/// [`crate::simd::taps::bytes::down`] with SSE4.1, for a width of 4 or a multiple of 8;
/// with AVX2 where the processor has it, for a multiple of 16.
pub(in crate::simd) fn down_bytes_sse41(
    input: &[i16],
    size: (usize, usize),
    taps: &[i16; 8],
    out: &mut [u8],
) {
    if size.0.is_multiple_of(16) && crate::simd::x86::wide() {
        return checked_wide!(super::wide::down(input, size, taps, out));
    }
    checked!(down_inner(input, size, taps, out));
}

/// Eight outputs of the first pass from the sixteen bytes `window` holds from the second
/// sample of the first output's window on: each output's pair of neighbours for one pair
/// of halved taps side by side, three times. A sum is at most 255 · 128.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight(window: &[u8; 16], [a, b, c]: &[__m128i; 3]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    let bytes = unsafe { _mm_loadu_si128(window.as_ptr().cast::<__m128i>()) };
    let first = _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8);
    let second = _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10);
    let third = _mm_setr_epi8(4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12);
    let of = |at: __m128i, taps: &__m128i| _mm_maddubs_epi16(_mm_shuffle_epi8(bytes, at), *taps);
    let sum = _mm_add_epi16(_mm_add_epi16(of(first, a), of(second, b)), of(third, c));
    _mm_srai_epi16::<2>(_mm_add_epi16(sum, _mm_set1_epi16(2)))
}

/// [`crate::simd::taps::bytes::along`] eight outputs at a time.
#[target_feature(enable = "sse4.1")]
fn along_inner(
    (samples, stride): Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    let [_, a, b, c, d, e, f, _] = taps.map(|t| i32::from(t / 2));
    let pair = |even: i32, odd: i32| _mm_set1_epi16(((even & 0xff) | (odd << 8)) as i16);
    let taps = [pair(a, b), pair(c, d), pair(e, f)];
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        let (parts, last) = line.as_chunks_mut::<8>();
        for (i, part) in parts.iter_mut().enumerate() {
            // The first and the last tap being nothing, the window's own ends aren't read:
            // thirteen bytes count, and sixteen are read where the row holds them.
            let from = row.get(8 * i + 1..).unwrap_or(&[]);
            match (from.first_chunk::<16>(), from.first_chunk::<13>()) {
                (Some(window), _) => store_i16(part, eight(window, &taps)),
                (None, Some(some)) => {
                    let mut window = [0u8; 16];
                    window.iter_mut().zip(some).for_each(|(d, &s)| *d = s);
                    store_i16(part, eight(&window, &taps));
                }
                _ => return,
            }
        }
        if let (Some(four), Some(some)) = (last.first_chunk_mut::<4>(), row.get(1..10)) {
            // A block 4 wide: its nine samples, then zeros for the outputs past it.
            let mut window = [0u8; 16];
            window.iter_mut().zip(some).for_each(|(d, &s)| *d = s);
            let mut lanes = [0; 8];
            store_i16(&mut lanes, eight(&window, &taps));
            let [a, b, c, d, ..] = lanes;
            *four = [a, b, c, d];
        }
    }
}

/// [`crate::simd::taps::bytes::down`] eight columns at a time: the sums of
/// [`super::down_inner`], narrowed to bytes, which holds them between 0 and 255.
#[target_feature(enable = "sse4.1")]
fn down_inner(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], out: &mut [u8]) {
    let taps = pairs(taps);
    for x in (0..w).step_by(8) {
        let mut held = Held::new(input, w, x);
        for r in 0..h {
            let both = held.next::<11>(input, w, (x, r), &taps);
            let mut lanes = [0u8; 8];
            // SAFETY: the array holds the 8 bytes written.
            unsafe {
                _mm_storel_epi64(
                    lanes.as_mut_ptr().cast::<__m128i>(),
                    _mm_packus_epi16(both, both),
                );
            }
            let line = out.get_mut(r * w + x..).unwrap_or(&mut []);
            let n = if w == 4 { 4 } else { 8 };
            if let Some(into) = line.get_mut(..n) {
                into.copy_from_slice(lanes.get(..n).unwrap_or(&[]));
            }
        }
    }
}
