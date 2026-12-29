//! The transforms with SSE4.1, eight columns at a time: each sum of products takes two lines
//! laid side by side, and the basis functions' symmetry halves the lines left again and again,
//! which leaves the exact sums the matrix has. Along a block's lines, eight of them turned into
//! columns go the same way.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_or_si128,
    _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_sra_epi32,
    _mm_sub_epi16, _mm_testz_si128, _mm_unpackhi_epi16, _mm_unpackhi_epi64, _mm_unpacklo_epi16,
};

use super::quantise::{Rounding, magnitudes, quantised};
use super::{along_line, load, store, total, turned};
use crate::transform::{Step, WIDE, forward_shifts};

/// For each of `M` results, the numbers each two of its lines are multiplied by, `P` pairs of
/// them, a pair filling a register.
pub(super) type Pairs<const M: usize, const P: usize> = [[[i16; 8]; P]; M];

/// The odd basis functions of `2 * M` points for the forward transform, by the first `M` of
/// their lines; or, `whole`, all functions of `M` points.
#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn forward_pairs<const M: usize, const P: usize>(whole: bool) -> Pairs<M, P> {
    let mut out = [[[0; 8]; P]; M];
    let mut r = 0;
    while r < M {
        let function = if whole {
            WIDE[r * 32 / M]
        } else {
            WIDE[(2 * r + 1) * 16 / M]
        };
        let mut i = 0;
        while i < 8 * P {
            out[r][i / 8][i % 8] = function[i / 8 * 2 + i % 2];
            i += 1;
        }
        r += 1;
    }
    out
}

static FORWARD_32: Pairs<16, 8> = forward_pairs(false);
static FORWARD_16: Pairs<8, 4> = forward_pairs(false);
static FORWARD_8: Pairs<4, 2> = forward_pairs(false);
static FORWARD_4: Pairs<4, 2> = forward_pairs(true);

/// How sums are rounded: what is added, and by how many bits they are then shifted down.
#[derive(Clone, Copy)]
pub(super) struct Shift {
    round: __m128i,
    by: __m128i,
}

impl Shift {
    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(super) fn new(by: u32) -> Self {
        Self {
            round: _mm_set1_epi32((1 << by) >> 1),
            by: _mm_cvtsi32_si128(by as i32),
        }
    }

    /// Two registers of sums rounded into one, within 16 bits.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(super) fn down(self, low: __m128i, high: __m128i) -> __m128i {
        _mm_packs_epi32(
            _mm_sra_epi32(_mm_add_epi32(low, self.round), self.by),
            _mm_sra_epi32(_mm_add_epi32(high, self.round), self.by),
        )
    }
}

/// Results `first`, `first + step` and so on of `out`: the sums of `lines`' products with the
/// numbers of `table`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn products<const M: usize, const P: usize>(
    lines: &[__m128i; M],
    table: &Pairs<M, P>,
    shift: Shift,
    (first, step): (usize, usize),
    out: &mut [__m128i; 32],
) {
    let mut beside = [[_mm_setzero_si128(); 2]; P];
    for (to, [a, b]) in beside.iter_mut().zip(lines.as_chunks::<2>().0) {
        *to = [_mm_unpacklo_epi16(*a, *b), _mm_unpackhi_epi16(*a, *b)];
    }
    for (to, function) in out.iter_mut().skip(first).step_by(step).zip(table) {
        let mut sums = [_mm_setzero_si128(); 2];
        for ([low, high], by) in beside.iter().zip(function) {
            let by = load(by);
            sums[0] = _mm_add_epi32(sums[0], _mm_madd_epi16(*low, by));
            sums[1] = _mm_add_epi32(sums[1], _mm_madd_epi16(*high, by));
        }
        *to = shift.down(sums[0], sums[1]);
    }
}

/// The sums of the outer lines of `lines` and the ones within them, and their differences.
#[inline]
#[target_feature(enable = "sse4.1")]
fn fold<const N: usize, const H: usize>(lines: &[__m128i; N]) -> [[__m128i; H]; 2] {
    let mut out = [[_mm_setzero_si128(); H]; 2];
    let [sums, differences] = &mut out;
    let pairs = lines.iter().zip(lines.iter().rev());
    for ((s, d), (&a, &b)) in sums.iter_mut().zip(differences).zip(pairs) {
        (*s, *d) = (_mm_add_epi16(a, b), _mm_sub_epi16(a, b));
    }
    out
}

/// Eight columns of `N` numbers through the forward transform. The magnitudes are at most
/// `32767 * 4 / N`, so that sums of as many as are folded together fit 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn columns<const N: usize>(lines: &[__m128i; N], shift: Shift, out: &mut [__m128i; 32]) {
    let zero = _mm_setzero_si128();
    let mut eight = [zero; 8];
    let mut four = [zero; 4];
    // How far apart the results of the part left are.
    let mut step = 1;
    if N == 32 {
        let [sums, differences] = fold::<N, 16>(lines);
        products(&differences, &FORWARD_32, shift, (1, 2), out);
        let [sums, differences] = fold::<16, 8>(&sums);
        products(&differences, &FORWARD_16, shift, (2, 4), out);
        (eight, step) = (sums, 4);
    } else if N == 16 {
        let [sums, differences] = fold::<N, 8>(lines);
        products(&differences, &FORWARD_16, shift, (1, 2), out);
        (eight, step) = (sums, 2);
    } else if let Some(lines) = lines.first_chunk::<8>() {
        eight = *lines;
    }
    let [sums, differences] = fold::<8, 4>(&eight);
    products(&differences, &FORWARD_8, shift, (step, 2 * step), out);
    four.copy_from_slice(&sums);
    products(&four, &FORWARD_4, shift, (0, 2 * step), out);
}

/// The forward transform of the residual `block` of `depth` bits, `N` lines of `N`, in its
/// place; or, with `step`, its levels, and whether there are any: if not, `block` holds nothing
/// of use. What `step` says can't come to a level isn't worked out.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn forward<const N: usize>(
    depth: u32,
    step: Option<&Step>,
    block: &mut [i16],
    between: &mut [i16],
) -> bool {
    let shifts = forward_shifts(N, depth);
    let limits = step.map(|step| step.limits::<N>(depth));
    let zero = _mm_setzero_si128();
    let (block, between) = (block.as_chunks_mut::<8>().0, between.as_chunks_mut::<8>().0);
    let across = N / 8;
    if let Some(limits) = limits {
        let mut energy = zero;
        for eight in block.iter().take(N * across) {
            let v = load(eight);
            energy = _mm_add_epi32(energy, _mm_madd_epi16(v, v));
        }
        if u64::from(total(energy) as u32) <= limits.block {
            return false;
        }
    }
    let shift = Shift::new(shifts[0]);
    let mut out = [zero; 32];
    for x in 0..across {
        let mut lines = [zero; N];
        for (to, from) in lines.iter_mut().zip(block.iter().skip(x).step_by(across)) {
            *to = load(from);
        }
        columns(&lines, shift, &mut out);
        let to = between.iter_mut().skip(x).step_by(across);
        for (to, &v) in to.zip(&out).take(N) {
            store(v, to);
        }
    }
    // The lines that can hold levels; the rest are zeros.
    let (mut held, mut count) = ([0u8; 32], 0);
    let lines = between
        .chunks_exact(across)
        .zip(block.chunks_exact_mut(across));
    for (y, (from, to)) in lines.enumerate().take(N) {
        if limits.is_some_and(|limits| magnitudes(from) <= limits.line) {
            to.fill([0; 8]);
        } else if let Some(slot) = held.get_mut(count) {
            *slot = y as u8;
            count += 1;
        }
    }
    let rounding = step.map(|step| Rounding::new(step));
    let mut any = zero;
    for held in held.get(..count).unwrap_or_default().chunks(8) {
        let these = along::<N>(held, shifts[1], rounding.as_ref(), between, block);
        any = _mm_or_si128(any, these);
    }
    _mm_testz_si128(any, any) == 0
}

/// How many lines are turned into columns together at the least, rather than taken one by one.
const TOGETHER: usize = 4;

/// The lines `held` of `between`, up to eight, through the forward transform, and the
/// quantiser if there is one, into those of `block`. Gives a register that is all zeros if
/// they are.
#[inline]
#[target_feature(enable = "sse4.1")]
fn along<const N: usize>(
    held: &[u8],
    shift: u32,
    rounding: Option<&Rounding>,
    between: &[[i16; 8]],
    block: &mut [[i16; 8]],
) -> __m128i {
    let zero = _mm_setzero_si128();
    let across = N / 8;
    let finish = |v| rounding.map_or(v, |rounding| quantised(v, rounding));
    let place = |y: u8| usize::from(y) * across..(usize::from(y) + 1) * across;
    let mut any = zero;
    // Whether the sums of as many numbers as are folded together may pass 16 bits. Added to
    // one that is small enough, `middle` leaves the bits of `high` clear.
    let (middle, high) = (
        _mm_set1_epi16((1 << 14 >> (across / 2)) as i16),
        -(1 << 15 >> (across / 2)),
    );
    let mut past = zero;
    let mut lines = [zero; N];
    if held.len() >= TOGETHER {
        for (x, to) in lines.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let mut eight = [zero; 8];
            for (to, &y) in eight.iter_mut().zip(held) {
                let from = between.get(usize::from(y) * across + x);
                *to = from.map_or(zero, |from| load(from));
                past = _mm_or_si128(past, _mm_add_epi16(*to, middle));
            }
            *to = turned(eight);
        }
    }
    if held.len() < TOGETHER || _mm_testz_si128(past, _mm_set1_epi16(high as i16)) == 0 {
        for &y in held {
            if let (Some(from), Some(to)) = (between.get(place(y)), block.get_mut(place(y))) {
                along_line(N, shift, from.as_flattened(), to.as_flattened_mut());
                for to in to {
                    let v = finish(load(to));
                    store(v, to);
                    any = _mm_or_si128(any, v);
                }
            }
        }
        return any;
    }
    let mut out = [zero; 32];
    columns(&lines, Shift::new(shift), &mut out);
    for (x, eight) in out.as_chunks::<8>().0.iter().enumerate().take(across) {
        let eight = turned(eight.map(finish));
        for (v, &y) in eight.into_iter().zip(held) {
            if let Some(to) = block.get_mut(usize::from(y) * across + x) {
                store(v, to);
            }
            any = _mm_or_si128(any, v);
        }
    }
    any
}

/// Four lines of four, two to a register, through both passes of a transform: the numbers of
/// `table` down the columns, then along the lines, rounded by `shifts`.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn four_by_four(
    mut a: __m128i,
    mut b: __m128i,
    [k, l, m, n]: &Pairs<4, 2>,
    shifts: [u32; 2],
) -> (__m128i, __m128i) {
    for shift in shifts {
        let shift = Shift::new(shift);
        let first = _mm_unpacklo_epi16(a, _mm_unpackhi_epi64(a, a));
        let second = _mm_unpacklo_epi16(b, _mm_unpackhi_epi64(b, b));
        let sum = |[p, q]: &[[i16; 8]; 2]| {
            _mm_add_epi32(
                _mm_madd_epi16(first, load(p)),
                _mm_madd_epi16(second, load(q)),
            )
        };
        (a, b) = (shift.down(sum(k), sum(l)), shift.down(sum(m), sum(n)));
        // Lines for columns.
        let (low, high) = (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b));
        (a, b) = (_mm_unpacklo_epi16(low, high), _mm_unpackhi_epi16(low, high));
    }
    (a, b)
}

/// [`forward`] of a block of 4x4.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn forward_4(depth: u32, step: Option<&Step>, block: &mut [i16; 16]) -> bool {
    let [first, second] = block.as_chunks_mut::<8>().0 else {
        return false;
    };
    let (mut a, mut b) = (load(first), load(second));
    if let Some(step) = step {
        let energy = total(_mm_add_epi32(_mm_madd_epi16(a, a), _mm_madd_epi16(b, b)));
        if u64::from(energy as u32) <= step.limits::<4>(depth).block {
            return false;
        }
    }
    (a, b) = four_by_four(a, b, &FORWARD_4, forward_shifts(4, depth));
    if let Some(rounding) = step.map(|step| Rounding::new(step)) {
        (a, b) = (quantised(a, &rounding), quantised(b, &rounding));
    }
    store(a, first);
    store(b, second);
    let any = _mm_or_si128(a, b);
    _mm_testz_si128(any, any) == 0
}
