//! Forming a prediction (`crate::simd::lines`) with SSE4.1: a line of 8 or 16 samples at a
//! time, a half-sample position's mean of two by PAVGB, which is `(a + b + 1) >> 1` exactly, and
//! of four in 16 bits.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_avg_epu8, _mm_cvtepu8_epi16, _mm_cvtsi128_si64,
    _mm_extract_epi64, _mm_loadl_epi64, _mm_loadu_si128, _mm_packus_epi16, _mm_set1_epi8,
    _mm_set1_epi16, _mm_setzero_si128, _mm_srli_epi16, _mm_sub_epi8, _mm_unpackhi_epi8,
    _mm_unpackhi_epi64, _mm_unpacklo_epi64, _mm_xor_si128,
};

use crate::predict::{Halves, Planes, PlanesMut, Target, View};
use crate::simd::rows::Rows;

/// The samples of `line`, 8 or 16, in the low lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load<const W: usize>(line: [u8; W]) -> __m128i {
    if let Some(v) = line.first_chunk::<16>() {
        // SAFETY: `v` holds the 16 samples this reads.
        unsafe { _mm_loadu_si128(v.as_ptr().cast()) }
    } else if let Some(v) = line.first_chunk::<8>() {
        // SAFETY: `v` holds the 8 samples this reads.
        unsafe { _mm_loadl_epi64(v.as_ptr().cast()) }
    } else {
        _mm_setzero_si128()
    }
}

/// The low `W` lanes of `v`, 8 or 16.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn low<const W: usize>(v: __m128i) -> [u8; W] {
    let mut out = [0; W];
    let (halves, _) = out.as_chunks_mut::<8>();
    let parts = [_mm_cvtsi128_si64(v), _mm_extract_epi64::<1>(v)];
    for (half, part) in halves.iter_mut().zip(parts) {
        *half = part.to_le_bytes();
    }
    out
}

/// The sums of `a`'s and `b`'s samples in 16 bits: lanes 0 to 7, then 8 to 15.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(a: __m128i, b: __m128i) -> [__m128i; 2] {
    let zero = _mm_setzero_si128();
    [
        _mm_add_epi16(_mm_cvtepu8_epi16(a), _mm_cvtepu8_epi16(b)),
        _mm_add_epi16(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero)),
    ]
}

/// `(a + b + c + d + 2) >> 2` in each lane, or with `DOWN` a 1 for the 2, from the sums [`pair`] gives of `a` and `b`, and of
/// `c` and `d`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mean_pairs<const DOWN: bool>([a, b]: [__m128i; 2], [c, d]: [__m128i; 2]) -> __m128i {
    let round = _mm_set1_epi16(if DOWN { 1 } else { 2 });
    _mm_packus_epi16(
        _mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(a, c), round)),
        _mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(b, d), round)),
    )
}

/// `(a + b + 1) >> 1` in each lane, or with `DOWN` `(a + b) >> 1`, one less where that sum is odd.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mean<const DOWN: bool>(a: __m128i, b: __m128i) -> __m128i {
    let up = _mm_avg_epu8(a, b);
    if DOWN {
        let odd = _mm_and_si128(_mm_xor_si128(a, b), _mm_set1_epi8(1));
        _mm_sub_epi8(up, odd)
    } else {
        up
    }
}

/// The lines of a prediction, `height` of them, each made by `put` from the samples `load`
/// gives of a line, those a sample to the right where it is told so: with a half-sample position
/// down, each line's samples, or their sums across, serve as the next line's top.
#[inline]
#[target_feature(enable = "sse4.1")]
fn each<const DOWN: bool, const HX: bool, const HY: bool>(
    height: usize,
    load: impl Fn(usize, bool) -> __m128i,
    mut put: impl FnMut(usize, __m128i),
) {
    match (HX, HY) {
        (false, true) => {
            let mut top = load(0, false);
            for j in 0..height {
                let bottom = load(j + 1, false);
                put(j, mean::<DOWN>(top, bottom));
                top = bottom;
            }
        }
        (true, true) => {
            let mut top = pair(load(0, false), load(0, true));
            for j in 0..height {
                let bottom = pair(load(j + 1, false), load(j + 1, true));
                put(j, mean_pairs::<DOWN>(top, bottom));
                top = bottom;
            }
        }
        _ => {
            for j in 0..height {
                let p = load(j, false);
                put(
                    j,
                    if HX {
                        mean::<DOWN>(p, load(j, true))
                    } else {
                        p
                    },
                );
            }
        }
    }
}

/// The lines a prediction `height` lines high reads from (x, y) of `src`, one more for a half-sample
/// position down (`hy`), and the same a sample to the right for one across (`hx`), if they are
/// all in the plane.
#[inline(always)]
fn read<'a, const W: usize>(
    src: &View<'a>,
    (x, y): (usize, usize),
    height: usize,
    (hx, hy): (bool, bool),
) -> Option<[Rows<'a, W>; 2]> {
    let first = src.start + y * src.stride + x;
    let count = height + usize::from(hy);
    let from = |first| Rows::over(src.data, first, src.stride, count);
    Some([from(first)?, from(first + usize::from(hx))?])
}

/// `crate::predict::width` for blocks `W` samples wide, the flags fixed. Every sample read is
/// checked to be in `src` before the first line, and every line's place in `t`; where they
/// aren't, the twin does the work, stopping where it stops.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lines<const W: usize, const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    t: &mut Target<'_>,
) {
    let (Some([near, next]), Some(mut out)) = (
        read::<W>(src, (x, y), t.height, (HX, HY)),
        Rows::<W, &mut [u8]>::new(t.data, t.offset, t.stride, t.height),
    ) else {
        crate::predict::width::<W, DOWN>(src, x, y, (HX, HY, AVG), t);
        return;
    };
    let from = |j: usize, right: bool| load(if right { next.row(j) } else { near.row(j) });
    let put = |j: usize, line: __m128i| {
        let line = if AVG {
            _mm_avg_epu8(load(out.row(j)), line)
        } else {
            line
        };
        out.put(j, low(line));
    };
    each::<DOWN, HX, HY>(t.height, from, put);
}

/// `crate::predict::width` for two blocks 8 samples wide at the same place in two planes of
/// the same shape, the flags fixed: both chroma planes, a line of each in one register. Where
/// a read or a line's place isn't in its plane, the twin does the work for each plane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lines_pair<const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    [cb_src, cr_src]: [&View<'_>; 2],
    x: usize,
    y: usize,
    [cb_t, cr_t]: [&mut Target<'_>; 2],
) {
    let same = cb_src.start == cr_src.start
        && cb_src.stride == cr_src.stride
        && (cb_t.offset, cb_t.stride, cb_t.height) == (cr_t.offset, cr_t.stride, cr_t.height);
    let height = cb_t.height;
    let reads = [cb_src, cr_src].map(|src| read::<8>(src, (x, y), height, (HX, HY)));
    let writes = (
        Rows::<8, &mut [u8]>::new(cb_t.data, cb_t.offset, cb_t.stride, height),
        Rows::<8, &mut [u8]>::new(cr_t.data, cr_t.offset, cr_t.stride, height),
    );
    let ([Some(cb), Some(cr)], (Some(mut to_cb), Some(mut to_cr)), true) = (reads, writes, same)
    else {
        crate::predict::width::<8, DOWN>(cb_src, x, y, (HX, HY, AVG), cb_t);
        crate::predict::width::<8, DOWN>(cr_src, x, y, (HX, HY, AVG), cr_t);
        return;
    };
    let ([cb, cb_next], [cr, cr_next]) = (cb, cr);
    let from = |j: usize, right: bool| {
        let (cb, cr) = if right {
            (cb_next.row(j), cr_next.row(j))
        } else {
            (cb.row(j), cr.row(j))
        };
        _mm_unpacklo_epi64(load(cb), load(cr))
    };
    let put = |j: usize, line: __m128i| {
        let line = if AVG {
            let held = _mm_unpacklo_epi64(load(to_cb.row(j)), load(to_cr.row(j)));
            _mm_avg_epu8(held, line)
        } else {
            line
        };
        to_cb.put(j, low(line));
        to_cr.put(j, low(_mm_unpackhi_epi64(line, line)));
    };
    each::<DOWN, HX, HY>(height, from, put);
}

/// [`lines_pair`] for the flags.
#[target_feature(enable = "sse4.1")]
pub(super) fn width_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    match flags {
        (false, false, false) => lines_pair::<DOWN, false, false, false>(src, x, y, t),
        (true, false, false) => lines_pair::<DOWN, true, false, false>(src, x, y, t),
        (false, true, false) => lines_pair::<DOWN, false, true, false>(src, x, y, t),
        (true, true, false) => lines_pair::<DOWN, true, true, false>(src, x, y, t),
        (false, false, true) => lines_pair::<DOWN, false, false, true>(src, x, y, t),
        (true, false, true) => lines_pair::<DOWN, true, false, true>(src, x, y, t),
        (false, true, true) => lines_pair::<DOWN, false, true, true>(src, x, y, t),
        (true, true, true) => lines_pair::<DOWN, true, true, true>(src, x, y, t),
    }
}

/// `crate::predict::width` with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(super) fn width<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    match flags {
        (false, false, false) => lines::<W, DOWN, false, false, false>(src, x, y, t),
        (true, false, false) => lines::<W, DOWN, true, false, false>(src, x, y, t),
        (false, true, false) => lines::<W, DOWN, false, true, false>(src, x, y, t),
        (true, true, false) => lines::<W, DOWN, true, true, false>(src, x, y, t),
        (false, false, true) => lines::<W, DOWN, false, false, true>(src, x, y, t),
        (true, false, true) => lines::<W, DOWN, true, false, true>(src, x, y, t),
        (false, true, true) => lines::<W, DOWN, false, true, true>(src, x, y, t),
        (true, true, true) => lines::<W, DOWN, true, true, true>(src, x, y, t),
    }
}

/// [`macroblock`] with luma's flags and whether to average fixed. A function of its own for each, so
/// that the count of its rows is known where they are read.
#[target_feature(enable = "sse4.1")]
fn luma<const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    src: &Planes<'_>,
    by: Halves,
    to: &mut PlanesMut<'_>,
) -> bool {
    let ([from, ..], [to_y, to_cb, to_cr]) = (src.planes, &mut to.planes);
    let from = Rows::<17>::over(from, src.at[0], src.stride[0], 17);
    let to_luma = Rows::<16, &mut [u8]>::new(to_y, to.at[0], to.stride[0], 16);
    let (Some(from), Some(mut to_luma)) = (from, to_luma) else {
        return false;
    };
    let chroma = ([&mut **to_cb, &mut **to_cr], to.at[1], to.stride[1]);
    if !both_chroma::<DOWN>(src, by, chroma) {
        return false;
    }
    let line = |j: usize, right: bool| load::<16>(from.part(j, usize::from(right)));
    each::<DOWN, HX, HY>(16, line, |j, line| {
        let line = if AVG {
            _mm_avg_epu8(load(to_luma.row(j)), line)
        } else {
            line
        };
        to_luma.put(j, low(line));
    });
    true
}

/// Chroma's part of [`macroblock`], the flags fixed: a line of each plane in one register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn chroma<'a, const DOWN: bool, const HX: bool, const HY: bool, const AVG: bool>(
    [cb, cr]: [&Rows<'_, 9>; 2],
    [to_cb, to_cr]: [&mut Rows<'a, 8, &'a mut [u8]>; 2],
) {
    let line = |j: usize, right: bool| {
        let right = usize::from(right);
        _mm_unpacklo_epi64(load::<8>(cb.part(j, right)), load::<8>(cr.part(j, right)))
    };
    each::<DOWN, HX, HY>(8, line, |j, line| {
        let line = if AVG {
            let held = _mm_unpacklo_epi64(load(to_cb.row(j)), load(to_cr.row(j)));
            _mm_avg_epu8(held, line)
        } else {
            line
        };
        to_cb.put(j, low(line));
        to_cr.put(j, low(_mm_unpackhi_epi64(line, line)));
    });
}

/// `crate::predict::macroblock` with SSE4.1 where luma is left alone, to both chroma planes at the
/// place and with the lines apart that are given.
#[target_feature(enable = "sse4.1")]
fn both_chroma<const DOWN: bool>(
    src: &Planes<'_>,
    by: Halves,
    ([to_cb, to_cr], to_at, to_stride): ([&mut [u8]; 2], usize, usize),
) -> bool {
    let ([_, cb, cr], [_, at], [_, stride]) = (src.planes, src.at, src.stride);
    let (Some(cb), Some(cr), Some(mut to_cb), Some(mut to_cr)) = (
        Rows::<9>::over(cb, at, stride, 9),
        Rows::<9>::over(cr, at, stride, 9),
        Rows::<8, &mut [u8]>::new(to_cb, to_at, to_stride, 8),
        Rows::<8, &mut [u8]>::new(to_cr, to_at, to_stride, 8),
    ) else {
        return false;
    };
    let (from, to) = ([&cb, &cr], [&mut to_cb, &mut to_cr]);
    match (by.chroma, by.average) {
        ((false, false), false) => chroma::<DOWN, false, false, false>(from, to),
        ((true, false), false) => chroma::<DOWN, true, false, false>(from, to),
        ((false, true), false) => chroma::<DOWN, false, true, false>(from, to),
        ((true, true), false) => chroma::<DOWN, true, true, false>(from, to),
        ((false, false), true) => chroma::<DOWN, false, false, true>(from, to),
        ((true, false), true) => chroma::<DOWN, true, false, true>(from, to),
        ((false, true), true) => chroma::<DOWN, false, true, true>(from, to),
        ((true, true), true) => chroma::<DOWN, true, true, true>(from, to),
    }
    true
}

/// `crate::predict::macroblock` with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(super) fn macroblock<const DOWN: bool>(
    src: &Planes<'_>,
    by: Halves,
    to: &mut PlanesMut<'_>,
) -> bool {
    let Some(halves) = by.luma else {
        let [_, cb, cr] = &mut to.planes;
        return both_chroma::<DOWN>(src, by, ([cb, cr], to.at[1], to.stride[1]));
    };
    match (halves, by.average) {
        ((false, false), false) => luma::<DOWN, false, false, false>(src, by, to),
        ((true, false), false) => luma::<DOWN, true, false, false>(src, by, to),
        ((false, true), false) => luma::<DOWN, false, true, false>(src, by, to),
        ((true, true), false) => luma::<DOWN, true, true, false>(src, by, to),
        ((false, false), true) => luma::<DOWN, false, false, true>(src, by, to),
        ((true, false), true) => luma::<DOWN, true, false, true>(src, by, to),
        ((false, true), true) => luma::<DOWN, false, true, true>(src, by, to),
        ((true, true), true) => luma::<DOWN, true, true, true>(src, by, to),
    }
}
