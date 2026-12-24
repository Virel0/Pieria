//! The deblocking filter with SSE4.1 ([`crate::simd`] says how it is exact): both segments of a
//! luma edge at once, a line in each of eight 16-bit lanes.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_blendv_epi8,
    _mm_cmpgt_epi16, _mm_cvtepu8_epi16, _mm_max_epi16, _mm_min_epi16, _mm_movemask_epi8,
    _mm_mullo_epi16, _mm_set1_epi16, _mm_set1_epi64x, _mm_setzero_si128, _mm_shufflehi_epi16,
    _mm_shufflelo_epi16, _mm_slli_epi16, _mm_srai_epi16, _mm_srli_epi16, _mm_sub_epi16,
    _mm_unpackhi_epi8, _mm_unpacklo_epi64,
};

use super::{four, half, narrow, narrow_four, put_columns, swapped, turned, turned_four, wide};
use crate::deblock::edge::{Edge, Place, Rules};
use crate::plane::{Part, Sample};

/// For each sample across an edge, from the farthest on the P side to the farthest on the Q
/// side, its value on each of the eight lines.
type Across = [__m128i; 8];

/// [`crate::simd::luma_edge`] with SSE4.1; None, with nothing done, where the edge's eight lines
/// aren't all there.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn luma_edge<S: Sample>(
    data: &mut [S],
    Place { at, stride, edge }: Place,
    rules: &Rules,
) -> Option<[Option<bool>; 2]> {
    let start = match edge {
        Edge::Vertical => at.checked_sub(4)?,
        Edge::Horizontal => at.checked_sub(4 * stride)?,
    };
    let mut rows = data.get(start..)?.chunks(stride.max(1));
    let none = [S::default(); 8];
    let mut lines = [&none; 8];
    for line in &mut lines {
        *line = rows.next()?.first_chunk::<8>()?;
    }
    let mut samples = match edge {
        Edge::Vertical => columns(lines),
        Edge::Horizontal => {
            let mut out = [_mm_setzero_si128(); 8];
            for (o, line) in out.iter_mut().zip(lines) {
                *o = wide(line);
            }
            out
        }
    };
    let done = filter(&mut samples, rules);
    if done == [None; 2] {
        return Some(done);
    }
    let rows = data.get_mut(start..)?.chunks_mut(stride.max(1));
    let rows = rows.filter_map(|r| r.first_chunk_mut::<8>());
    match edge {
        Edge::Vertical => put_columns(&samples, rows),
        Edge::Horizontal => {
            for (to, &v) in rows.zip(&samples) {
                narrow(v, to);
            }
        }
    }
    Some(done)
}

/// The columns of eight lines.
#[inline]
#[target_feature(enable = "sse4.1")]
fn columns<S: Sample>(lines: [&[S; 8]; 8]) -> Across {
    let zero = _mm_setzero_si128();
    let mut out = [zero; 8];
    if let Part::Words(_) = S::part(&[]) {
        for (o, line) in out.iter_mut().zip(lines) {
            *o = wide(line);
        }
        return turned(out);
    }
    let mut pairs = [zero; 4];
    for (pair, &[a, b]) in pairs.iter_mut().zip(lines.as_chunks::<2>().0) {
        *pair = _mm_unpacklo_epi64(half(a), half(b));
    }
    for (o, v) in out.as_chunks_mut::<2>().0.iter_mut().zip(swapped(pairs)) {
        *o = [_mm_cvtepu8_epi16(v), _mm_unpackhi_epi8(v, zero)];
    }
    out
}

/// A number for each segment in its four lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn each([a, b]: [i16; 2]) -> __m128i {
    let four = |v: i16| _mm_set1_epi64x((u64::from(v as u16) * 0x0001_0001_0001_0001) as i64);
    _mm_unpacklo_epi64(four(a), four(b))
}

/// The first line's number of each segment in its four lanes, and the last line's.
#[inline]
#[target_feature(enable = "sse4.1")]
fn ends(v: __m128i) -> [__m128i; 2] {
    [
        _mm_shufflehi_epi16::<0>(_mm_shufflelo_epi16::<0>(v)),
        _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(v)),
    ]
}

/// `v` no further than `by` from `from`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn near(v: __m128i, from: __m128i, by: __m128i) -> __m128i {
    let (least, most) = (_mm_sub_epi16(from, by), _mm_add_epi16(from, by));
    _mm_min_epi16(_mm_max_epi16(v, least), most)
}

/// Decides how to filter each segment, and filters it. Says of each whether the strong filter
/// ran, or nothing if it was left alone.
#[inline]
#[target_feature(enable = "sse4.1")]
fn filter(samples: &mut Across, rules: &Rules) -> [Option<bool>; 2] {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = *samples;
    let (beta, tc) = (each(rules.beta), each(rules.tc));
    let second = |a: __m128i, b: __m128i, c: __m128i| {
        _mm_abs_epi16(_mm_sub_epi16(_mm_add_epi16(a, c), _mm_slli_epi16::<1>(b)))
    };
    let (dp, dq) = (second(p2, p1, p0), second(q2, q1, q0));
    let across = _mm_add_epi16(dp, dq);
    // The first and last lines of a segment decide for its four.
    let both = |v: __m128i| {
        let [first, last] = ends(v);
        _mm_add_epi16(first, last)
    };
    let on = _mm_cmpgt_epi16(beta, both(across));
    let lanes = _mm_movemask_epi8(on);
    if lanes == 0 {
        return [None; 2];
    }
    let apart = |a: __m128i, b: __m128i| _mm_abs_epi16(_mm_sub_epi16(a, b));
    let five = _mm_add_epi16(_mm_slli_epi16::<2>(tc), tc);
    let step = _mm_srli_epi16::<1>(_mm_add_epi16(five, _mm_set1_epi16(1)));
    let flat = _mm_and_si128(
        _mm_and_si128(
            _mm_cmpgt_epi16(_mm_srli_epi16::<2>(beta), _mm_slli_epi16::<1>(across)),
            _mm_cmpgt_epi16(
                _mm_srli_epi16::<3>(beta),
                _mm_add_epi16(apart(p3, p0), apart(q0, q3)),
            ),
        ),
        _mm_cmpgt_epi16(step, apart(p0, q0)),
    );
    let [first, last] = ends(flat);
    let strong = _mm_and_si128(on, _mm_and_si128(first, last));
    let strong_lanes = _mm_movemask_epi8(strong);

    let mut new = [p2, p1, p0, q0, q1, q2];
    if strong_lanes != lanes {
        let side = _mm_srli_epi16::<3>(_mm_add_epi16(beta, _mm_srli_epi16::<1>(beta)));
        let further = [both(dp), both(dq)];
        let further = further.map(|d| _mm_cmpgt_epi16(side, d));
        let [p, q] = [[p2, p1, p0], [q2, q1, q0]];
        let [a, b, c, d] = normal(p, q, tc, further, _mm_set1_epi16(rules.most));
        new = [p2, a, b, c, d, q2];
    }
    if strong_lanes != 0 {
        for (new, v) in new.iter_mut().zip(strongly(samples, tc)) {
            *new = _mm_blendv_epi8(*new, v, strong);
        }
    }
    // A segment left alone, and a side kept as it is, keep what they had.
    let [[p_a, q_a], [p_b, q_b]] = rules.keep.map(|k| k.map(|k| -i16::from(k)));
    let [on_p, on_q] = [[p_a, p_b], [q_a, q_b]].map(|k| _mm_andnot_si128(each(k), on));
    let old = samples.iter_mut().skip(1);
    for ((old, new), on) in old.zip(new).zip([on_p, on_p, on_p, on_q, on_q, on_q]) {
        *old = _mm_blendv_epi8(*old, new, on);
    }
    [1, 1 << 8].map(|lane| (lanes & lane != 0).then_some(strong_lanes & lane != 0))
}

/// The three samples each side by the strong filter (8-389 to 8-394), from P's farthest on.
#[inline]
#[target_feature(enable = "sse4.1")]
fn strongly([p3, p2, p1, p0, q0, q1, q2, q3]: &Across, tc: __m128i) -> [__m128i; 6] {
    let add = |a: __m128i, b: __m128i| _mm_add_epi16(a, b);
    let twice = |a: __m128i| _mm_slli_epi16::<1>(a);
    let (two, by) = (_mm_set1_epi16(2), twice(tc));
    let four = twice(two);
    // One side, from its nearest sample on: `a`, `b`, `c` and `d`, with `o` and `n` the
    // nearest two of the other side.
    let side = |[a, b, c, d]: [__m128i; 4], [o, n]: [__m128i; 2]| {
        // a + b + o.
        let middle = add(add(a, b), o);
        let v0 = add(add(twice(middle), add(c, n)), four);
        let v1 = add(add(middle, c), two);
        let v2 = add(add(add(middle, c), twice(add(c, d))), four);
        [
            near(_mm_srli_epi16::<3>(v0), a, by),
            near(_mm_srli_epi16::<2>(v1), b, by),
            near(_mm_srli_epi16::<3>(v2), c, by),
        ]
    };
    let [a0, a1, a2] = side([*p0, *p1, *p2, *p3], [*q0, *q1]);
    let [b0, b1, b2] = side([*q0, *q1, *q2, *q3], [*p0, *p1]);
    [a2, a1, a0, b0, b1, b2]
}

/// p1, p0, q0 and q1 by the normal filter (8-396 to 8-404); `further` says where p1 and q1
/// change too.
#[inline]
#[target_feature(enable = "sse4.1")]
fn normal(
    [p2, p1, p0]: [__m128i; 3],
    [q2, q1, q0]: [__m128i; 3],
    tc: __m128i,
    further: [__m128i; 2],
    most: __m128i,
) -> [__m128i; 4] {
    let (zero, one) = (_mm_setzero_si128(), _mm_set1_epi16(1));
    let (add, sub) = (
        |a: __m128i, b: __m128i| _mm_add_epi16(a, b),
        |a: __m128i, b: __m128i| _mm_sub_epi16(a, b),
    );
    let times = |a: __m128i, by: i16| _mm_mullo_epi16(a, _mm_set1_epi16(by));
    let delta = sub(times(sub(q0, p0), 9), times(sub(q1, p1), 3));
    let delta = _mm_srai_epi16::<4>(add(delta, _mm_set1_epi16(8)));
    // A line whose step is too large to come from the blocks stays as it is.
    let on = _mm_cmpgt_epi16(times(tc, 10), _mm_abs_epi16(delta));
    let delta = near(delta, zero, tc);
    let half = _mm_srli_epi16::<1>(tc);
    let beside = |far: __m128i, middle: __m128i, close: __m128i, delta: __m128i, more: __m128i| {
        let mean = _mm_srli_epi16::<1>(add(add(far, close), one));
        let by = near(
            _mm_srai_epi16::<1>(add(sub(mean, middle), delta)),
            zero,
            half,
        );
        add(middle, _mm_and_si128(by, _mm_and_si128(on, more)))
    };
    let a = beside(p2, p1, p0, delta, further[0]);
    let d = beside(q2, q1, q0, sub(zero, delta), further[1]);
    let delta = _mm_and_si128(delta, on);
    let clip = |v: __m128i| _mm_min_epi16(_mm_max_epi16(v, zero), most);
    [clip(a), clip(add(p0, delta)), clip(sub(q0, delta)), clip(d)]
}

/// [`crate::simd::chroma_edge`] with SSE4.1; None, with nothing done, where the edge's four lines
/// aren't all there.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn chroma_edge<S: Sample>(
    data: &mut [S],
    Place { at, stride, edge }: Place,
    tc: i16,
    keep: [bool; 2],
    most: i16,
) -> Option<()> {
    let start = match edge {
        Edge::Vertical => at.checked_sub(2)?,
        Edge::Horizontal => at.checked_sub(2 * stride)?,
    };
    let mut lines = [_mm_setzero_si128(); 4];
    let mut rows = data.get(start..)?.chunks(stride.max(1));
    for line in &mut lines {
        *line = four(rows.next()?.first_chunk::<4>()?);
    }
    let [p1, p0, q0, q1] = match edge {
        Edge::Vertical => turned_four(lines),
        Edge::Horizontal => lines,
    };
    let zero = _mm_setzero_si128();
    let (tc, most) = (_mm_set1_epi16(tc), _mm_set1_epi16(most));
    let delta = _mm_add_epi16(
        _mm_slli_epi16::<2>(_mm_sub_epi16(q0, p0)),
        _mm_add_epi16(_mm_sub_epi16(p1, q1), _mm_set1_epi16(4)),
    );
    let delta = near(_mm_srai_epi16::<3>(delta), zero, tc);
    let clip = |v: __m128i| _mm_min_epi16(_mm_max_epi16(v, zero), most);
    let [keep_p, keep_q] = keep;
    let p0 = if keep_p {
        p0
    } else {
        clip(_mm_add_epi16(p0, delta))
    };
    let q0 = if keep_q {
        q0
    } else {
        clip(_mm_sub_epi16(q0, delta))
    };
    let lines = match edge {
        Edge::Vertical => turned_four([p1, p0, q0, q1]),
        Edge::Horizontal => [p1, p0, q0, q1],
    };
    let rows = data.get_mut(start..)?.chunks_mut(stride.max(1));
    for (to, v) in rows.filter_map(|r| r.first_chunk_mut()).zip(lines) {
        narrow_four(v, to);
    }
    Some(())
}
