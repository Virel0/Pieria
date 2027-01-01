//! The two passes of the eight-tap filter for samples held in bytes with AVX2, for a
//! width that is a multiple of 16: [`super::bytes`]'s sixteen outputs at a time, eight to
//! each half of a register.

use std::arch::x86_64::{
    __m128i, __m256i, _mm_loadu_si128, _mm_setr_epi8, _mm_storeu_si128, _mm256_add_epi16,
    _mm256_add_epi32, _mm256_broadcastsi128_si256, _mm256_castsi128_si256, _mm256_castsi256_si128,
    _mm256_inserti128_si256, _mm256_loadu_si256, _mm256_madd_epi16, _mm256_maddubs_epi16,
    _mm256_max_epi16, _mm256_min_epi16, _mm256_packs_epi32, _mm256_packus_epi16,
    _mm256_permute4x64_epi64, _mm256_set1_epi16, _mm256_set1_epi32, _mm256_setzero_si256,
    _mm256_shuffle_epi8, _mm256_srai_epi16, _mm256_srai_epi32, _mm256_storeu_si256,
    _mm256_unpackhi_epi16, _mm256_unpacklo_epi16,
};

use crate::simd::taps::bytes::Source;

/// Sixteen outputs of the first pass from the bytes `lo` holds from the second sample of
/// the first output's window on and `hi` from eight samples further: each output's pair
/// of neighbours for one pair of halved taps side by side, three times. A sum is at most
/// 255 · 128.
#[inline]
#[target_feature(enable = "avx2")]
fn sixteen(lo: &[u8; 16], hi: &[u8; 16], [a, b, c]: &[__m256i; 3]) -> __m256i {
    // SAFETY: each array holds the 16 bytes read.
    let (lo, hi) = unsafe {
        (
            _mm_loadu_si128(lo.as_ptr().cast::<__m128i>()),
            _mm_loadu_si128(hi.as_ptr().cast::<__m128i>()),
        )
    };
    let bytes = _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(lo), hi);
    let at = |v: __m128i| _mm256_broadcastsi128_si256(v);
    let first = at(_mm_setr_epi8(
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8,
    ));
    let second = at(_mm_setr_epi8(
        2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10,
    ));
    let third = at(_mm_setr_epi8(
        4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12,
    ));
    let of =
        |at: __m256i, taps: &__m256i| _mm256_maddubs_epi16(_mm256_shuffle_epi8(bytes, at), *taps);
    let sum = _mm256_add_epi16(_mm256_add_epi16(of(first, a), of(second, b)), of(third, c));
    _mm256_srai_epi16::<2>(_mm256_add_epi16(sum, _mm256_set1_epi16(2)))
}

/// The sixteen bytes of `row` from `from` on; where it holds thirteen and no more, those
/// and zeros, which no output counts.
#[inline]
fn window(row: &[u8], from: usize) -> Option<[u8; 16]> {
    let rest = row.get(from..)?;
    match (rest.first_chunk::<16>(), rest.first_chunk::<13>()) {
        (Some(all), _) => Some(*all),
        (None, Some(some)) => {
            let mut window = [0u8; 16];
            window.iter_mut().zip(some).for_each(|(d, &s)| *d = s);
            Some(window)
        }
        _ => None,
    }
}

/// [`crate::simd::taps::bytes::along`] sixteen outputs at a time, for a width that is a
/// multiple of 16.
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn along(
    (samples, stride): Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    let [_, a, b, c, d, e, f, _] = taps.map(|t| i32::from(t / 2));
    let pair = |even: i32, odd: i32| _mm256_set1_epi16(((even & 0xff) | (odd << 8)) as i16);
    let taps = [pair(a, b), pair(c, d), pair(e, f)];
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        for (i, part) in line.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            // The first and the last tap being nothing, the window's own ends aren't read.
            let (Some(lo), Some(hi)) = (window(row, 16 * i + 1), window(row, 16 * i + 9)) else {
                return;
            };
            let made = sixteen(&lo, &hi, &taps);
            // SAFETY: the array holds the 16 values written.
            unsafe { _mm256_storeu_si256(part.as_mut_ptr().cast::<__m256i>(), made) };
        }
    }
}

/// Two rows' values interleaved, half of each half of the registers at a time.
#[inline]
#[target_feature(enable = "avx2")]
fn interleaved(a: __m256i, b: __m256i) -> [__m256i; 2] {
    [_mm256_unpacklo_epi16(a, b), _mm256_unpackhi_epi16(a, b)]
}

/// Sixteen values of row `r` of `input`, `w` wide, from column `x` on; zeros where it has
/// none.
#[inline]
#[target_feature(enable = "avx2")]
fn column(input: &[i16], w: usize, (x, r): (usize, usize)) -> __m256i {
    let row = input
        .get(r * w + x..)
        .and_then(|row| row.first_chunk::<16>());
    match row {
        // SAFETY: the array holds the 16 values read.
        Some(row) => unsafe { _mm256_loadu_si256(row.as_ptr().cast::<__m256i>()) },
        None => _mm256_setzero_si256(),
    }
}

/// The sums of the second pass for sixteen columns at a time, each rounded by `BITS` bits and
/// held to 16, row by row to `put` with the row and the first column: as
/// [`super::down_inner`] goes eight at a time, two rows interleaved serve three outputs,
/// two rows apart, so each new row is read and interleaved once.
#[inline]
#[target_feature(enable = "avx2")]
fn sums<const BITS: i32>(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    mut put: impl FnMut((usize, usize), __m256i),
) {
    let [_, a, b, c, d, e, f, _] = taps.map(i32::from);
    let [a, b, c] = [(a, b), (c, d), (e, f)]
        .map(|(even, odd)| _mm256_set1_epi32((even & 0xffff) | (odd << 16)));
    let half = _mm256_set1_epi32(1 << (BITS - 1));
    for x in (0..w).step_by(16) {
        // The pairs of rows 1 and 2, 2 and 3, and so on to 5 and 6 of an output's eight.
        let mut before = column(input, w, (x, 1));
        let mut pairs = [[_mm256_setzero_si256(); 2]; 5];
        for (k, pair) in pairs.iter_mut().enumerate() {
            let row = column(input, w, (x, k + 2));
            *pair = interleaved(before, row);
            before = row;
        }
        for r in 0..h {
            let [one, next, two, after, three] = pairs;
            let sum = |i: usize| {
                let of = |pair: [__m256i; 2], taps| {
                    _mm256_madd_epi16(if i == 0 { pair[0] } else { pair[1] }, taps)
                };
                let sum = _mm256_add_epi32(_mm256_add_epi32(of(one, a), of(two, b)), of(three, c));
                _mm256_srai_epi32::<BITS>(_mm256_add_epi32(sum, half))
            };
            let both = _mm256_packs_epi32(sum(0), sum(1));
            let row = column(input, w, (x, r + 7));
            pairs = [next, two, after, three, interleaved(before, row)];
            before = row;
            put((r, x), both);
        }
    }
}

/// [`crate::simd::taps::bytes::down`] sixteen columns at a time, for a width that is a
/// multiple of 16.
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn down(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    out: &mut [u8],
) {
    sums::<11>(input, (w, h), taps, |(r, x), both| {
        // Narrowed, each half holds its eight bytes twice: the first of each, together.
        let bytes = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packus_epi16(both, both));
        let line = out
            .get_mut(r * w + x..)
            .and_then(|l| l.first_chunk_mut::<16>());
        if let Some(line) = line {
            // SAFETY: the array holds the 16 bytes written.
            unsafe {
                _mm_storeu_si128(
                    line.as_mut_ptr().cast::<__m128i>(),
                    _mm256_castsi256_si128(bytes),
                );
            }
        }
    });
}

/// [`crate::simd::taps::down`] sixteen columns at a time, for a width that is a multiple
/// of 16: the sums held between 0 and `max`.
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn down_wide(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    let (zero, top) = (_mm256_setzero_si256(), _mm256_set1_epi16(max as i16));
    sums::<11>(input, (w, h), taps, |(r, x), both| {
        let held = _mm256_min_epi16(_mm256_max_epi16(both, zero), top);
        let line = out
            .get_mut(r * w + x..)
            .and_then(|l| l.first_chunk_mut::<16>());
        if let Some(line) = line {
            // SAFETY: the array holds the 16 values written.
            unsafe { _mm256_storeu_si256(line.as_mut_ptr().cast::<__m256i>(), held) };
        }
    });
}

/// [`crate::simd::taps::part`] sixteen columns at a time, for a width that is a multiple
/// of 16.
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn part(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    sums::<7>(input, (w, h), taps, |(r, x), both| {
        let line = out
            .get_mut(r * w + x..)
            .and_then(|l| l.first_chunk_mut::<16>());
        if let Some(line) = line {
            // SAFETY: the array holds the 16 values written.
            unsafe { _mm256_storeu_si256(line.as_mut_ptr().cast::<__m256i>(), both) };
        }
    });
}
