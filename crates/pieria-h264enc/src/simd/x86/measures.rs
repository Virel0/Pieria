//! Sums of differences, plain and transformed, with SSE4.1 (and the SSE2 and SSSE3 it
//! implies).

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_add_epi32, _mm_blend_epi16, _mm_cvtepu8_epi16,
    _mm_cvtsi128_si32, _mm_madd_epi16, _mm_maddubs_epi16, _mm_max_epi16, _mm_sad_epu8,
    _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128, _mm_shuffle_epi32, _mm_slli_epi32,
    _mm_srli_epi32, _mm_sub_epi16, _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpackhi_epi32,
    _mm_unpackhi_epi64, _mm_unpacklo_epi8, _mm_unpacklo_epi16, _mm_unpacklo_epi32,
    _mm_unpacklo_epi64,
};

use super::{load_8, load_16};

/// [`crate::pixels::sad`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn sad<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    rows: &[&[u8; W]; H],
) -> u32 {
    checked!(sad_sse41(source, rows))
}

/// [`crate::pixels::sad_within`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn sad_within<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    checked!(sad_within_sse41(source, lines, x, limit))
}

/// [`crate::pixels::sad_plane`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn sad_plane<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    checked!(sad_plane_sse41(source, plane, start, stride))
}

/// [`crate::pixels::satd`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn satd<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    checked!(satd_sse41(a, b))
}

/// [`crate::pixels::satd_4x4`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn satd_4x4(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    checked!(satd_4x4_sse41(a, b))
}

/// [`crate::pixels::satd_8x8`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn satd_8x8<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    checked!(satd_8x8_sse41(a, b))
}

/// [`crate::pixels::squares`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn squares<const W: usize, const H: usize>(
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    checked!(squares_sse41(a, b))
}

/// Eight samples at a time: their differences in 16-bit lanes, and a 32-bit lane for the squares
/// of each two, which holds those of a macroblock many times over.
#[inline]
#[target_feature(enable = "sse4.1")]
fn squares_sse41<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    const { assert!(W.is_multiple_of(8)) };
    let mut sum = _mm_setzero_si128();
    for (a, b) in a.iter().zip(b) {
        for x in (0..W).step_by(8) {
            let (a, b) = (load_8(a, x), load_8(b, x));
            let apart = _mm_sub_epi16(_mm_cvtepu8_epi16(a), _mm_cvtepu8_epi16(b));
            sum = _mm_add_epi32(sum, _mm_madd_epi16(apart, apart));
        }
    }
    both_halves(_mm_add_epi32(sum, _mm_shuffle_epi32::<0b10_11_00_01>(sum)))
}

/// [`crate::pixels::sums`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn sums(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    checked!(sums_sse41(y))
}

/// Eight lines at a time: a 32-bit lane takes two squares a line.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sums_sse41(y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    let zero = _mm_setzero_si128();
    let mut out = [[0; 2]; 4];
    for (lines, out) in y.as_chunks::<8>().0.iter().zip(out.as_chunks_mut::<2>().0) {
        let (mut sum, mut left, mut right) = (zero, zero, zero);
        for line in lines {
            let v = load_16(line, 0);
            sum = _mm_add_epi32(sum, _mm_sad_epu8(v, zero));
            let (a, b) = (_mm_unpacklo_epi8(v, zero), _mm_unpackhi_epi8(v, zero));
            left = _mm_add_epi32(left, _mm_madd_epi16(a, a));
            right = _mm_add_epi32(right, _mm_madd_epi16(b, b));
        }
        let all = |v| both_halves(_mm_add_epi32(v, _mm_shuffle_epi32::<0b10_11_00_01>(v)));
        let first = |v| _mm_cvtsi128_si32(v) as u32;
        *out = [
            [first(sum), all(left)],
            [first(_mm_unpackhi_epi64(sum, sum)), all(right)],
        ];
    }
    out
}

/// The low 32 bits of the sum of the two halves.
#[inline]
#[target_feature(enable = "sse4.1")]
fn both_halves(v: __m128i) -> u32 {
    _mm_cvtsi128_si32(_mm_add_epi32(v, _mm_unpackhi_epi64(v, v))) as u32
}

/// The sum of eight lanes, each at most 32767.
#[inline]
#[target_feature(enable = "sse4.1")]
fn total(v: __m128i) -> u32 {
    let pairs = _mm_madd_epi16(v, _mm_set1_epi16(1));
    both_halves(_mm_add_epi32(
        pairs,
        _mm_shuffle_epi32::<0b10_11_00_01>(pairs),
    ))
}

#[target_feature(enable = "sse4.1")]
fn sad_sse41<const W: usize, const H: usize>(source: &[[u8; W]; H], rows: &[&[u8; W]; H]) -> u32 {
    const { assert!(W.is_multiple_of(8)) };
    let mut sum = _mm_setzero_si128();
    if W == 8 {
        for (s, r) in source
            .as_chunks::<2>()
            .0
            .iter()
            .zip(rows.as_chunks::<2>().0)
        {
            let ([s0, s1], [r0, r1]) = (s, r);
            let s = _mm_unpacklo_epi64(load_8(s0, 0), load_8(s1, 0));
            let r = _mm_unpacklo_epi64(load_8(*r0, 0), load_8(*r1, 0));
            sum = _mm_add_epi32(sum, _mm_sad_epu8(s, r));
        }
        return both_halves(sum);
    }
    for (s, r) in source.iter().zip(rows) {
        for x in (0..W).step_by(16) {
            sum = _mm_add_epi32(sum, _mm_sad_epu8(load_16(s, x), load_16(*r, x)));
        }
    }
    both_halves(sum)
}

#[target_feature(enable = "sse4.1")]
fn sad_within_sse41<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    const { assert!(W == 8 || W == 16) };
    let mut total = 0;
    for (source, lines) in source.chunks(8).zip(lines.chunks(8)) {
        let mut sum = _mm_setzero_si128();
        for (s, line) in source.iter().zip(lines) {
            sum = _mm_add_epi32(
                sum,
                if W == 8 {
                    _mm_sad_epu8(load_8(s, 0), load_8(line, x))
                } else {
                    _mm_sad_epu8(load_16(s, 0), load_16(line, x))
                },
            );
        }
        total += both_halves(sum);
        if total >= limit {
            break;
        }
    }
    total
}

#[target_feature(enable = "sse4.1")]
fn sad_plane_sse41<const W: usize, const H: usize>(
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    const { assert!(W == 8) };
    let mut sum = _mm_setzero_si128();
    for (n, s) in source.iter().enumerate() {
        let line = load_8(plane, start + n * stride);
        sum = _mm_add_epi32(sum, _mm_sad_epu8(load_8(s, 0), line));
    }
    both_halves(sum)
}

/// Sums and differences.
#[inline]
#[target_feature(enable = "sse4.1")]
fn butterfly(a: __m128i, b: __m128i) -> (__m128i, __m128i) {
    (_mm_add_epi16(a, b), _mm_sub_epi16(a, b))
}

/// The 16-bit lanes of `a` and `b` in turn: the low halves', then the high ones'.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mix_1(a: __m128i, b: __m128i) -> (__m128i, __m128i) {
    (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b))
}

/// [`mix_1`] for pairs of lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mix_2(a: __m128i, b: __m128i) -> (__m128i, __m128i) {
    (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b))
}

/// [`mix_1`] for halves.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mix_4(a: __m128i, b: __m128i) -> (__m128i, __m128i) {
    (_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b))
}

/// The larger magnitude of each lane: half of `|a + b| + |a − b|`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn larger((a, b): (__m128i, __m128i)) -> __m128i {
    _mm_max_epi16(_mm_abs_epi16(a), _mm_abs_epi16(b))
}

/// The differences of the 8 samples from column `x` of two lines.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn apart(a: &[u8], b: &[u8], x: usize) -> __m128i {
    _mm_sub_epi16(
        _mm_cvtepu8_epi16(load_8(a, x)),
        _mm_cvtepu8_epi16(load_8(b, x)),
    )
}

/// The differences of lines of 16 samples, or of two of 8, first added up by neighbours, then
/// subtracted: the first step across.
#[inline]
#[target_feature(enable = "sse4.1")]
fn neighbours(a: __m128i, b: __m128i) -> [__m128i; 2] {
    let (plus, minus) = (_mm_set1_epi8(1), _mm_set1_epi16(-255));
    // The products take their first factor unsigned: 1 and 1, and 1 and -1 times the samples.
    [
        _mm_sub_epi16(_mm_maddubs_epi16(a, plus), _mm_maddubs_epi16(b, plus)),
        _mm_sub_epi16(_mm_maddubs_epi16(a, minus), _mm_maddubs_epi16(b, minus)),
    ]
}

/// Half the magnitudes of the 4x4 Hadamard transforms of four blocks side by side, or two and
/// two, whose [`neighbours`]' sums or differences the lines hold: at most 4080 a lane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn half_done([a, b, c, d]: [__m128i; 4]) -> __m128i {
    let ((s0, d0), (s1, d1)) = (butterfly(a, b), butterfly(c, d));
    let ((a, b), (c, d)) = (butterfly(s0, s1), butterfly(d0, d1));
    // The last step across takes lanes 0 and 1 of each pair; two lines' go side by side.
    let last = |a: __m128i, b: __m128i| {
        let first = _mm_blend_epi16::<0b1010_1010>(a, _mm_slli_epi32::<16>(b));
        let second = _mm_blend_epi16::<0b1010_1010>(_mm_srli_epi32::<16>(a), b);
        larger((first, second))
    };
    _mm_add_epi16(last(a, b), last(c, d))
}

/// Blocks of up to 16x16: two sums of four lines each, eight of which a 16-bit lane has room for.
#[target_feature(enable = "sse4.1")]
fn satd_sse41<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    const { assert!((W == 8 || W == 16) && H.is_multiple_of(8) && H <= 16) };
    let mut sum = _mm_setzero_si128();
    let mut add = |lines: [[__m128i; 2]; 4]| {
        let done = _mm_add_epi16(
            half_done(lines.map(|[sums, _]| sums)),
            half_done(lines.map(|[_, apart]| apart)),
        );
        sum = _mm_add_epi16(sum, done);
    };
    if W == 16 {
        for (a, b) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            let at = |n: usize| match (a.get(n), b.get(n)) {
                (Some(a), Some(b)) => neighbours(load_16(a, 0), load_16(b, 0)),
                _ => [_mm_setzero_si128(); 2],
            };
            add([at(0), at(1), at(2), at(3)]);
        }
    } else {
        // Two lots of four lines side by side.
        for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
            let two = |lines: &[[u8; W]; 8], n: usize| match (lines.get(n), lines.get(n + 4)) {
                (Some(one), Some(two)) => _mm_unpacklo_epi64(load_8(one, 0), load_8(two, 0)),
                _ => _mm_setzero_si128(),
            };
            let at = |n: usize| neighbours(two(a, n), two(b, n));
            add([at(0), at(1), at(2), at(3)]);
        }
    }
    total(sum)
}

#[target_feature(enable = "sse4.1")]
fn satd_4x4_sse41(a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    let (a, b) = (load_16(a.as_flattened(), 0), load_16(b.as_flattened(), 0));
    let zero = _mm_setzero_si128();
    // Lines 0 and 1, then 2 and 3.
    let top = _mm_sub_epi16(_mm_cvtepu8_epi16(a), _mm_cvtepu8_epi16(b));
    let bottom = _mm_sub_epi16(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero));
    // Down: lines a pair apart, then neighbours; and across the same way.
    let (s, d) = butterfly(top, bottom);
    let (s, d) = mix_4(s, d);
    let (s, d) = butterfly(s, d);
    let (l, r) = mix_1(s, d);
    let (l, r) = mix_2(l, r);
    let (s, d) = butterfly(l, r);
    total(larger(mix_4(s, d)))
}

#[target_feature(enable = "sse4.1")]
fn satd_8x8_sse41<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    let mut sum = 0;
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for x in (0..W).step_by(8) {
            let mut rows = [_mm_setzero_si128(); 8];
            for ((row, a), b) in rows.iter_mut().zip(a).zip(b) {
                *row = apart(a, b, x);
            }
            sum += (2 * eight(rows) + 2) >> 2;
        }
    }
    sum
}

/// Half the sum of magnitudes of an 8x8 block's Hadamard transform. Of differences of
/// samples, a lane is at most 8160 after two of the three steps across, and the last step's
/// four sums of larger magnitudes add up to at most 32640 a lane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> u32 {
    let ((a, b), (c, d)) = (butterfly(a, b), butterfly(c, d));
    let ((e, f), (g, h)) = (butterfly(e, f), butterfly(g, h));
    let ((a, c), (b, d)) = (butterfly(a, c), butterfly(b, d));
    let ((e, g), (f, h)) = (butterfly(e, g), butterfly(f, h));
    let ((a, e), (b, f)) = (butterfly(a, e), butterfly(b, f));
    let ((c, g), (d, h)) = (butterfly(c, g), butterfly(d, h));
    // Across: columns four apart, a pair apart, then neighbours, each step mixing the lines
    // so that the next step's columns lie in two registers.
    let far = |(a, b): (__m128i, __m128i)| {
        let (l, r) = mix_1(a, b);
        butterfly(l, r)
    };
    let ((a, b), (c, d), (e, f), (g, h)) = (far((a, b)), far((c, d)), far((e, f)), far((g, h)));
    let pairs = |(a, b): (__m128i, __m128i)| {
        let (l, r) = mix_2(a, b);
        butterfly(l, r)
    };
    let ((a, c), (b, d)) = (pairs((a, c)), pairs((b, d)));
    let ((e, g), (f, h)) = (pairs((e, g)), pairs((f, h)));
    let one = _mm_add_epi16(larger(mix_4(a, e)), larger(mix_4(b, f)));
    let two = _mm_add_epi16(larger(mix_4(c, g)), larger(mix_4(d, h)));
    total(_mm_add_epi16(one, two))
}
