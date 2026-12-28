//! The inverse transform with SSE4.1: eight columns at a time, as the forward one goes, then
//! eight lines turned into columns. Only the columns and lines that hold coefficients count.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cmpeq_epi16, _mm_madd_epi16, _mm_movemask_epi8, _mm_or_si128,
    _mm_set1_epi16, _mm_setzero_si128, _mm_sub_epi32, _mm_testz_si128, _mm_unpackhi_epi16,
    _mm_unpacklo_epi16,
};

use super::transform::{Pairs, Shift, four_by_four};
use super::{load, store, turned};
use crate::transform::WIDE;

/// For each of the first `M` results of `2 * M` points, the numbers its odd lines are
/// multiplied by, two lines after each other; or, `whole`, for each of `M` points those of all
/// its lines.
#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn inverse_pairs<const M: usize, const P: usize>(whole: bool) -> Pairs<M, P> {
    let mut out = [[[0; 8]; P]; M];
    let mut y = 0;
    while y < M {
        let mut i = 0;
        while i < 8 * P {
            // Line `k` of those taken.
            let k = i / 8 * 2 + i % 2;
            out[y][i / 8][i % 8] = if whole {
                WIDE[k * 32 / M][y]
            } else {
                WIDE[(2 * k + 1) * 16 / M][y]
            };
            i += 1;
        }
        y += 1;
    }
    out
}

static INVERSE_32: Pairs<16, 8> = inverse_pairs(false);
static INVERSE_16: Pairs<8, 4> = inverse_pairs(false);
static INVERSE_8: Pairs<4, 2> = inverse_pairs(false);
static INVERSE_4: Pairs<4, 2> = inverse_pairs(true);

/// Sums of 32 bits for eight columns.
type Wide = [__m128i; 2];

/// The sums of the products of `lines`, every `step`th from `first` on, with the numbers of
/// `table`, for as many pairs of lines as start before line `used`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn products<const N: usize, const M: usize, const P: usize>(
    lines: &[__m128i; N],
    (first, step): (usize, usize),
    used: usize,
    table: &Pairs<M, P>,
) -> [Wide; M] {
    let zero = _mm_setzero_si128();
    let mut beside = [[zero; 2]; P];
    let pairs = used.saturating_sub(first).div_ceil(2 * step).min(P);
    for (p, to) in beside.iter_mut().enumerate().take(pairs) {
        let line = |k: usize| lines.get(first + k * step).copied().unwrap_or(zero);
        let (a, b) = (line(2 * p), line(2 * p + 1));
        *to = [_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b)];
    }
    let mut out = [[zero; 2]; M];
    for ([low, high], numbers) in out.iter_mut().zip(table) {
        for ([a, b], by) in beside.iter().zip(numbers).take(pairs) {
            let by = load(by);
            *low = _mm_add_epi32(*low, _mm_madd_epi16(*a, by));
            *high = _mm_add_epi32(*high, _mm_madd_epi16(*b, by));
        }
    }
    out
}

/// The results of the even lines and of the odd ones together: their sums, and backwards their
/// differences.
#[inline]
#[target_feature(enable = "sse4.1")]
fn unfold<const H: usize, const N: usize>(even: &[Wide; H], odd: &[Wide; H]) -> [Wide; N] {
    let mut out = [[_mm_setzero_si128(); 2]; N];
    let (first, second) = out.split_at_mut(H);
    let to = first.iter_mut().zip(second.iter_mut().rev());
    for ((sum, difference), (e, o)) in to.zip(even.iter().zip(odd)) {
        *sum = [_mm_add_epi32(e[0], o[0]), _mm_add_epi32(e[1], o[1])];
        *difference = [_mm_sub_epi32(e[0], o[0]), _mm_sub_epi32(e[1], o[1])];
    }
    out
}

/// Eight columns of `N` numbers, zeros from line `used` on, through the inverse transform.
#[inline]
#[target_feature(enable = "sse4.1")]
fn columns<const N: usize>(
    lines: &[__m128i; N],
    used: usize,
    shift: Shift,
    out: &mut [__m128i; 32],
) {
    let step = N / 8;
    let whole = products(lines, (0, 2 * step), used, &INVERSE_4);
    let odd = products(lines, (step, 2 * step), used, &INVERSE_8);
    let eight: [Wide; 8] = unfold(&whole, &odd);
    let mut finish = |results: &[Wide]| {
        for (to, &[low, high]) in out.iter_mut().zip(results) {
            *to = shift.down(low, high);
        }
    };
    if N == 8 {
        return finish(&eight);
    }
    let odd = products(lines, (step / 2, step), used, &INVERSE_16);
    let sixteen: [Wide; 16] = unfold(&eight, &odd);
    if N == 16 {
        return finish(&sixteen);
    }
    let odd = products(lines, (1, 2), used, &INVERSE_32);
    let all: [Wide; 32] = unfold(&sixteen, &odd);
    finish(&all);
}

/// How many lines of `block` hold coefficients, and how many columns, up to their last ones.
#[inline]
#[target_feature(enable = "sse4.1")]
fn used<const N: usize>(block: &[[i16; 8]]) -> [usize; 2] {
    let zero = _mm_setzero_si128();
    let across = N / 8;
    let mut last = 0;
    let mut columns = [zero; 4];
    for (y, line) in block.chunks_exact(across).enumerate().take(N) {
        let mut any = zero;
        for (all, eight) in columns.iter_mut().zip(line) {
            let v = load(eight);
            any = _mm_or_si128(any, v);
            *all = _mm_or_si128(*all, v);
        }
        if _mm_testz_si128(any, any) == 0 {
            last = y + 1;
        }
    }
    let wide = columns.iter().enumerate().rev().find_map(|(x, &all)| {
        let zeros = _mm_movemask_epi8(_mm_cmpeq_epi16(all, zero)) as u32;
        let held = !zeros & 0xFFFF;
        (held != 0).then(|| 8 * x + (32 - held.leading_zeros() as usize).div_ceil(2))
    });
    [last, wide.unwrap_or(0)]
}

/// The inverse transform of the coefficients `block`, `N` lines of `N`, to a residual of
/// `depth` bits in their place.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn inverse<const N: usize>(depth: u32, block: &mut [i16], between: &mut [i16]) {
    let zero = _mm_setzero_si128();
    let across = N / 8;
    let (block, between) = (block.as_chunks_mut::<8>().0, between.as_chunks_mut::<8>().0);
    let [high, wide] = used::<N>(block);
    if high <= 1 && wide <= 1 {
        // The mean alone: one value everywhere.
        let mean = block.first().map_or(0, |line| i32::from(line[0]));
        let first = (64 * mean + 64) >> 7;
        let value = (64 * first + (1 << (19 - depth))) >> (20 - depth);
        let value = _mm_set1_epi16(value.clamp(-32768, 32767) as i16);
        for to in block.iter_mut().take(N * across) {
            store(value, to);
        }
        return;
    }
    let mut out = [zero; 32];
    let shift = Shift::new(7);
    for x in 0..wide.div_ceil(8) {
        let mut lines = [zero; N];
        let from = block.iter().skip(x).step_by(across);
        for (to, from) in lines.iter_mut().zip(from).take(high) {
            *to = load(from);
        }
        columns(&lines, high, shift, &mut out);
        let to = between.iter_mut().skip(x).step_by(across);
        for (to, &v) in to.zip(&out).take(N) {
            store(v, to);
        }
    }
    let shift = Shift::new(20 - depth);
    let bands = between
        .as_chunks::<N>()
        .0
        .iter()
        .zip(block.as_chunks_mut::<N>().0);
    for (from, to) in bands.take(across) {
        let mut lines = [zero; N];
        let eights = lines.as_chunks_mut::<8>().0.iter_mut();
        for (x, eight) in eights.enumerate().take(wide.div_ceil(8)) {
            let mut these = [zero; 8];
            for (to, from) in these.iter_mut().zip(from.iter().skip(x).step_by(across)) {
                *to = load(from);
            }
            *eight = turned(these);
        }
        columns(&lines, wide, shift, &mut out);
        for (x, eight) in out.as_chunks::<8>().0.iter().enumerate().take(across) {
            let to = to.iter_mut().skip(x).step_by(across);
            for (to, v) in to.zip(turned(*eight)) {
                store(v, to);
            }
        }
    }
}

/// [`inverse`] of a block of 4x4.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn inverse_4(depth: u32, block: &mut [i16; 16]) {
    if let [first, second] = block.as_chunks_mut::<8>().0 {
        let (a, b) = four_by_four(load(first), load(second), &INVERSE_4, [7, 20 - depth]);
        store(a, first);
        store(b, second);
    }
}
