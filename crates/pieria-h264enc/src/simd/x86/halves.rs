//! The samples at half places around a block, with SSE4.1 (and the SSSE3 it implies).

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cvtepu8_epi16, _mm_madd_epi16, _mm_maddubs_epi16,
    _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16, _mm_setr_epi8, _mm_setzero_si128,
    _mm_shuffle_epi8, _mm_slli_epi16, _mm_srai_epi16, _mm_srai_epi32, _mm_storel_epi64,
    _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::{load_8, load_16};
use crate::interp::{Half, Line, Plane, TAKEN};

/// [`crate::simd::half`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn half(
    half: Half,
    lines: &[Line<'_>],
    (first, columns): (usize, usize),
    out: &mut Plane,
) {
    checked!(half_sse41(half, lines, (first, columns), out));
}

/// Eight columns at a time, two more by the last eight, which overlap the ones before; they go
/// to `out` from column `first` on.
#[target_feature(enable = "sse4.1")]
fn half_sse41(half: Half, lines: &[Line<'_>], (first, columns): (usize, usize), out: &mut Plane) {
    let last = (!columns.is_multiple_of(8)).then(|| columns - 8);
    for x in (0..columns / 8).map(|x| 8 * x).chain(last) {
        match half {
            Half::Across => {
                for (out, line) in out.iter_mut().zip(lines.iter().skip(2)) {
                    store(out, first + x, rounded(sums(line, x)));
                }
            }
            Half::Down => {
                let row = |line: Line<'_>| _mm_cvtepu8_epi16(load_8(line, x + 2));
                slid(lines, out, first + x, row, |six| rounded(down(six)));
            }
            Half::Centre => kept(lines, out, (x, first + x)),
        }
    }
}

/// Stores in each line of `out` from column `x` on what `of` makes of the six registers `row`
/// makes of its lines: six registers that move up a line at a time, so that each line is made
/// once and none is stored.
#[inline]
#[target_feature(enable = "sse4.1")]
fn slid(
    lines: &[Line<'_>],
    out: &mut Plane,
    x: usize,
    row: impl Fn(Line<'_>) -> __m128i,
    of: impl Fn(&[__m128i; 6]) -> __m128i,
) {
    let Some((first, rest)) = lines.split_first_chunk::<5>() else {
        return;
    };
    let [a, b, c, d, e] = first.map(&row);
    let mut six = [a, b, c, d, e, e];
    for (out, line) in out.iter_mut().zip(rest) {
        let [.., last] = &mut six;
        *last = row(line);
        store(out, x, of(&six));
        let [_, b, c, d, e, f] = six;
        six = [b, c, d, e, f, f];
    }
}

/// Stores in each line of `out` from column `to` on the samples half a sample both ways from
/// those of `lines` from column `x + 2` on. The sums across are all made first and kept: they and the sums down them
/// take more registers than there are, so the two aren't done line by line as [`slid`] does.
#[inline]
#[target_feature(enable = "sse4.1")]
fn kept(lines: &[Line<'_>], out: &mut Plane, (x, to): (usize, usize)) {
    // A macroblock's lines and a partition's are turned into an array of their own length, which
    // clears nothing first.
    let zero = _mm_setzero_si128();
    let (whole, part, other);
    let rows: &[__m128i] = if let Ok(lines) = <&[Line<'_>; TAKEN]>::try_from(lines) {
        whole = std::array::from_fn::<_, TAKEN, _>(|n| lines.get(n).map_or(zero, |l| sums(l, x)));
        &whole
    } else if let Ok(lines) = <&[Line<'_>; TAKEN - 8]>::try_from(lines) {
        part = std::array::from_fn::<_, { TAKEN - 8 }, _>(|n| {
            lines.get(n).map_or(zero, |l| sums(l, x))
        });
        &part
    } else {
        let mut rows = [zero; TAKEN];
        for (into, line) in rows.iter_mut().zip(lines) {
            *into = sums(line, x);
        }
        other = rows;
        other.get(..lines.len()).unwrap_or_default()
    };
    for (out, six) in out.iter_mut().zip(rows.windows(6)) {
        if let Some(six) = six.first_chunk::<6>() {
            store(out, to, centre(six));
        }
    }
}

/// The 6-tap sums across `line` of the 8 samples from column `x + 2` on.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sums(line: Line<'_>, x: usize) -> __m128i {
    let v = load_16(line, x);
    across([
        _mm_shuffle_epi8(
            v,
            _mm_setr_epi8(0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8),
        ),
        _mm_shuffle_epi8(
            v,
            _mm_setr_epi8(2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10),
        ),
        _mm_shuffle_epi8(
            v,
            _mm_setr_epi8(4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12),
        ),
    ])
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
