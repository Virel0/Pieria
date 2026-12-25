//! The samples at half places around a block, with SSE4.1 (and the SSSE3 it implies).

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cvtepu8_epi16, _mm_madd_epi16, _mm_maddubs_epi16,
    _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16, _mm_setr_epi8, _mm_setzero_si128,
    _mm_shuffle_epi8, _mm_slli_epi16, _mm_srai_epi16, _mm_srai_epi32, _mm_srli_si128,
    _mm_storel_epi64, _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::load_16;
use crate::interp::{Halves, Lines, TAKEN};

/// [`crate::interp::fill`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn halves(lines: &Lines, size: (usize, usize), out: &mut Halves) {
    checked!(halves_sse41(lines, size, out));
}

/// Eight columns at a time, those of the last eight overlapping the ones before.
#[target_feature(enable = "sse4.1")]
fn halves_sse41(lines: &Lines, (width, height): (usize, usize), out: &mut Halves) {
    column(lines, 0, height, out);
    if width > 8 {
        column(lines, 8, height, out);
    }
    column(lines, width - 6, height, out);
}

/// `a` and `b` in turn in every 16-bit half of a register of bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn two(a: i8, b: i8) -> __m128i {
    _mm_set1_epi16(i16::from_le_bytes([a as u8, b as u8]))
}

/// The 6-tap sums (8-241) of 8 lanes, from the samples the filter takes first and second side
/// by side, third and fourth, and fifth and sixth.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across([ab, cd, ef]: [__m128i; 3]) -> __m128i {
    let sides = _mm_add_epi16(
        _mm_maddubs_epi16(ab, two(1, -5)),
        _mm_maddubs_epi16(ef, two(-5, 1)),
    );
    _mm_add_epi16(sides, _mm_maddubs_epi16(cd, two(20, 20)))
}

/// The sums of the six 16-bit lines' first and last, second and fifth, and middle two.
#[inline]
#[target_feature(enable = "sse4.1")]
fn folded([a, b, c, d, e, f]: &[__m128i; 6]) -> [__m128i; 3] {
    [
        _mm_add_epi16(*a, *f),
        _mm_add_epi16(*b, *e),
        _mm_add_epi16(*c, *d),
    ]
}

/// `(sums + 16) >> 5` clipped to 8 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn rounded(sums: __m128i) -> __m128i {
    let v = _mm_srai_epi16::<5>(_mm_add_epi16(sums, _mm_set1_epi16(16)));
    _mm_packus_epi16(v, v)
}

/// The 6-tap sums down six lines of samples, as `far + 5 (4 middle − near)`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn down(rows: &[__m128i; 6]) -> __m128i {
    let [far, near, middle] = folded(rows);
    let v = _mm_sub_epi16(_mm_slli_epi16::<2>(middle), near);
    _mm_add_epi16(far, _mm_add_epi16(v, _mm_slli_epi16::<2>(v)))
}

/// The sums' own 6-tap sums, rounded and clipped to 8 bits (8-247): `far − 5 near + 20 middle +
/// 512` of the sums of two, which fit 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn centre(sums: &[__m128i; 6]) -> __m128i {
    let [far, near, middle] = folded(sums);
    let sides = pair_of(1, -5);
    let inside = pair_of(20, 512);
    let one = _mm_set1_epi16(1);
    let low = _mm_add_epi32(
        _mm_madd_epi16(_mm_unpacklo_epi16(far, near), sides),
        _mm_madd_epi16(_mm_unpacklo_epi16(middle, one), inside),
    );
    let high = _mm_add_epi32(
        _mm_madd_epi16(_mm_unpackhi_epi16(far, near), sides),
        _mm_madd_epi16(_mm_unpackhi_epi16(middle, one), inside),
    );
    let v = _mm_packs_epi32(_mm_srai_epi32::<10>(low), _mm_srai_epi32::<10>(high));
    _mm_packus_epi16(v, v)
}

/// `a` and `b` in turn in every pair of 16-bit lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair_of(a: i16, b: i16) -> __m128i {
    _mm_unpacklo_epi16(_mm_set1_epi16(a), _mm_set1_epi16(b))
}

/// Stores the low half of `v` in `row` from column `x` on.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(row: &mut [u8], x: usize, v: __m128i) {
    if let Some(s) = row.get_mut(x..).and_then(<[u8]>::first_chunk_mut::<8>) {
        // SAFETY: the array holds the 8 bytes written.
        unsafe { _mm_storel_epi64(s.as_mut_ptr().cast::<__m128i>(), v) };
    }
}

/// Columns `x` to `x + 7` of every plane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn column(lines: &Lines, x: usize, height: usize, out: &mut Halves) {
    let turn = |a: i8| {
        let b = a + 1;
        _mm_setr_epi8(
            a,
            b,
            a + 1,
            b + 1,
            a + 2,
            b + 2,
            a + 3,
            b + 3,
            a + 4,
            b + 4,
            a + 5,
            b + 5,
            a + 6,
            b + 6,
            a + 7,
            b + 7,
        )
    };
    let turns = [turn(0), turn(2), turn(4)];
    // Every line's samples in 16 bits, and its sums across.
    let mut rows = [_mm_setzero_si128(); TAKEN];
    let mut sums = [_mm_setzero_si128(); TAKEN];
    let held = rows.iter_mut().zip(&mut sums).zip(lines);
    for ((row, sum), line) in held.take(height + 7) {
        let v = load_16(line, x);
        *row = _mm_cvtepu8_epi16(_mm_srli_si128::<2>(v));
        *sum = across(turns.map(|turn| _mm_shuffle_epi8(v, turn)));
    }
    let whole = out.whole.iter_mut().zip(&mut out.across);
    let half = out.down.iter_mut().zip(&mut out.centre);
    let six = rows.windows(6).zip(sums.windows(6));
    let planes = whole.zip(half).take(height + 2);
    for (((whole, b), (h, j)), (rows, sums)) in planes.zip(six) {
        let (Some(rows), Some(sums)) = (rows.first_chunk::<6>(), sums.first_chunk::<6>()) else {
            return;
        };
        let ([_, _, row, ..], [_, _, sum, ..]) = (rows, sums);
        store(whole, x, _mm_packus_epi16(*row, *row));
        store(b, x, rounded(*sum));
        store(h, x, rounded(down(rows)));
        store(j, x, centre(sums));
    }
}
