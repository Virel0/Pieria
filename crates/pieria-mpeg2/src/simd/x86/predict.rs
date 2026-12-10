//! Forming a prediction (`crate::simd::lines`) with SSE4.1: a line of 8 or 16 samples at a
//! time, a half-sample position's mean of two by PAVGB, which is `(a + b + 1) >> 1` exactly, and
//! of four in 16 bits.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_avg_epu8, _mm_cvtepu8_epi16, _mm_cvtsi64_si128, _mm_cvtsi128_si64,
    _mm_extract_epi64, _mm_loadl_epi64, _mm_loadu_si128, _mm_packus_epi16, _mm_set1_epi16,
    _mm_setzero_si128, _mm_srli_epi16, _mm_unpackhi_epi8, _mm_unpacklo_epi64,
};

use crate::predict::{Target, View};

/// `W` samples (8 or 16) from `data` at `at`, in the low lanes, or zeros if `data` doesn't
/// hold them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load<const W: usize>(data: &[u8], at: usize) -> __m128i {
    match data.get(at..at + W) {
        // SAFETY: reads 16 bytes from a slice just found to hold them.
        Some(v) if W == 16 => unsafe { _mm_loadu_si128(v.as_ptr().cast()) },
        // SAFETY: reads 8 bytes from a slice just found to hold them.
        Some(v) => unsafe { _mm_loadl_epi64(v.as_ptr().cast()) },
        None => _mm_setzero_si128(),
    }
}

/// The low `W` lanes of `v` into `out`, which holds `W` samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store<const W: usize>(v: __m128i, out: &mut [u8]) {
    let (low, high) = out.split_at_mut(8.min(out.len()));
    if let Some(low) = low.first_chunk_mut::<8>() {
        *low = _mm_cvtsi128_si64(v).to_le_bytes();
    }
    if W == 16
        && let Some(high) = high.first_chunk_mut::<8>()
    {
        *high = _mm_extract_epi64::<1>(v).to_le_bytes();
    }
}

/// `W` samples (8 or 16) from `read` at `at`, in the low lanes.
///
/// # Safety
///
/// `read` must hold `at + W` samples.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn load_at<const W: usize>(read: &[u8], at: usize) -> __m128i {
    // SAFETY: the caller made sure `read` holds `at + W` samples, all this reads.
    unsafe {
        let p = read.as_ptr().add(at);
        if W == 16 {
            _mm_loadu_si128(p.cast())
        } else {
            _mm_loadl_epi64(p.cast())
        }
    }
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

/// `(a + b + c + d + 2) >> 2` in each lane, from the sums [`pair`] gives of `a` and `b`, and of
/// `c` and `d`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn mean_pairs([a, b]: [__m128i; 2], [c, d]: [__m128i; 2]) -> __m128i {
    let two = _mm_set1_epi16(2);
    _mm_packus_epi16(
        _mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(a, c), two)),
        _mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(b, d), two)),
    )
}

/// The lines of a prediction, `height` of them, each made by `put` from the samples `load`
/// gives at an offset from the first line's: with a half-sample position down, each line's
/// samples, or their sums across, serve as the next line's top.
#[inline]
#[target_feature(enable = "sse4.1")]
fn each<const HX: bool, const HY: bool>(
    height: usize,
    stride: usize,
    load: impl Fn(usize) -> __m128i,
    mut put: impl FnMut(usize, __m128i),
) {
    let below = if HY { stride } else { 0 };
    match (HX, HY) {
        (false, true) => {
            let mut top = load(0);
            for j in 0..height {
                let bottom = load(j * stride + below);
                put(j, _mm_avg_epu8(top, bottom));
                top = bottom;
            }
        }
        (true, true) => {
            let mut top = pair(load(0), load(1));
            for j in 0..height {
                let a = j * stride + below;
                let bottom = pair(load(a), load(a + 1));
                put(j, mean_pairs(top, bottom));
                top = bottom;
            }
        }
        _ => {
            for j in 0..height {
                let a = j * stride;
                let p = load(a);
                put(j, if HX { _mm_avg_epu8(p, load(a + 1)) } else { p });
            }
        }
    }
}

/// How many samples a prediction `height` lines of `W` reads from its first: `height - 1`
/// lines of `stride`, and one more line and sample for half-sample positions.
fn span<const W: usize>(height: usize, stride: usize, (hx, hy): (bool, bool)) -> usize {
    height.saturating_sub(1) * stride + if hy { stride } else { 0 } + usize::from(hx) + W
}

/// `crate::predict::width` for blocks `W` samples wide, the flags fixed. Every sample read is
/// checked to be in `src` before the first line, and every line's place in `t`; where they
/// aren't, the twin does the work, stopping where it stops.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lines<const W: usize, const HX: bool, const HY: bool, const AVG: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    t: &mut Target<'_>,
) {
    let first = src.start + y * src.stride + x;
    let span = span::<W>(t.height, src.stride, (HX, HY));
    let ends = t.offset + t.height.saturating_sub(1) * t.stride + W;
    let (Some(read), true) = (src.data.get(first..first + span), ends <= t.data.len()) else {
        crate::predict::width::<W>(src, x, y, (HX, HY, AVG), t);
        return;
    };
    // SAFETY: line j < height reads from `j * src.stride` to at most
    // `j * src.stride + below + next + W`, at most `span`, `read`'s length.
    let from = |a: usize| unsafe { load_at::<W>(read, a) };
    let put = |j: usize, line: __m128i| {
        let d = t.offset + j * t.stride;
        if let Some(out) = t.data.get_mut(d..d + W) {
            let line = if AVG {
                _mm_avg_epu8(load::<W>(out, 0), line)
            } else {
                line
            };
            store::<W>(line, out);
        }
    };
    each::<HX, HY>(t.height, src.stride, from, put);
}

/// `crate::predict::width` for two blocks 8 samples wide at the same place in two planes of
/// the same shape, the flags fixed: both chroma planes, a line of each in one register. Where
/// a read or a line's place isn't in its plane, the twin does the work for each plane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lines_pair<const HX: bool, const HY: bool, const AVG: bool>(
    [cb_src, cr_src]: [&View<'_>; 2],
    x: usize,
    y: usize,
    [cb_t, cr_t]: [&mut Target<'_>; 2],
) {
    let first = cb_src.start + y * cb_src.stride + x;
    let span = span::<8>(cb_t.height, cb_src.stride, (HX, HY));
    let ends = cb_t.offset + cb_t.height.saturating_sub(1) * cb_t.stride + 8;
    let same = cb_src.start == cr_src.start
        && cb_src.stride == cr_src.stride
        && (cb_t.offset, cb_t.stride, cb_t.height) == (cr_t.offset, cr_t.stride, cr_t.height);
    let reads = (
        cb_src.data.get(first..first + span),
        cr_src.data.get(first..first + span),
    );
    let fits = ends <= cb_t.data.len() && ends <= cr_t.data.len();
    let ((Some(cb), Some(cr)), true) = (reads, same && fits) else {
        crate::predict::width::<8>(cb_src, x, y, (HX, HY, AVG), cb_t);
        crate::predict::width::<8>(cr_src, x, y, (HX, HY, AVG), cr_t);
        return;
    };
    // SAFETY: line j < height reads from `j * stride` to at most
    // `j * stride + below + next + 8` of each plane, at most `span`, each read's length.
    let from = |a: usize| unsafe { _mm_unpacklo_epi64(load_at::<8>(cb, a), load_at::<8>(cr, a)) };
    let put = |j: usize, line: __m128i| {
        let d = cb_t.offset + j * cb_t.stride;
        if let (Some(b), Some(r)) = (cb_t.data.get_mut(d..d + 8), cr_t.data.get_mut(d..d + 8)) {
            let v = if AVG {
                _mm_avg_epu8(_mm_unpacklo_epi64(load::<8>(b, 0), load::<8>(r, 0)), line)
            } else {
                line
            };
            let (low, high) = (_mm_cvtsi128_si64(v), _mm_extract_epi64::<1>(v));
            if let (Some(b), Some(r)) = (b.first_chunk_mut::<8>(), r.first_chunk_mut::<8>()) {
                (*b, *r) = (low.to_le_bytes(), high.to_le_bytes());
            }
        }
    };
    each::<HX, HY>(cb_t.height, cb_src.stride, from, put);
}

/// [`lines_pair`] for the flags.
#[target_feature(enable = "sse4.1")]
pub(super) fn width_pair(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    match flags {
        (false, false, false) => lines_pair::<false, false, false>(src, x, y, t),
        (true, false, false) => lines_pair::<true, false, false>(src, x, y, t),
        (false, true, false) => lines_pair::<false, true, false>(src, x, y, t),
        (true, true, false) => lines_pair::<true, true, false>(src, x, y, t),
        (false, false, true) => lines_pair::<false, false, true>(src, x, y, t),
        (true, false, true) => lines_pair::<true, false, true>(src, x, y, t),
        (false, true, true) => lines_pair::<false, true, true>(src, x, y, t),
        (true, true, true) => lines_pair::<true, true, true>(src, x, y, t),
    }
}

/// `crate::predict::width` with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(super) fn width<const W: usize>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    match flags {
        (false, false, false) => lines::<W, false, false, false>(src, x, y, t),
        (true, false, false) => lines::<W, true, false, false>(src, x, y, t),
        (false, true, false) => lines::<W, false, true, false>(src, x, y, t),
        (true, true, false) => lines::<W, true, true, false>(src, x, y, t),
        (false, false, true) => lines::<W, false, false, true>(src, x, y, t),
        (true, false, true) => lines::<W, true, false, true>(src, x, y, t),
        (false, true, true) => lines::<W, false, true, true>(src, x, y, t),
        (true, true, true) => lines::<W, true, true, true>(src, x, y, t),
    }
}
