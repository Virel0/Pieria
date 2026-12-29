//! Sample adaptive offset with SSE4.1, sixteen bytes at a time: sorting a line's samples into
//! the categories, and adding the categories' offsets.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi32, _mm_adds_epi8, _mm_and_si128, _mm_cmpeq_epi8,
    _mm_loadu_si128, _mm_max_epu8, _mm_sad_epu8, _mm_set1_epi8, _mm_setzero_si128,
    _mm_shuffle_epi8, _mm_storeu_si128, _mm_sub_epi8, _mm_sub_epi32, _mm_xor_si128,
};

use super::total;

#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[u8; 16]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The first sixteen of `from`, with zeros after the last.
#[inline(always)]
fn padded(from: &[u8]) -> [u8; 16] {
    let mut out = [0; 16];
    for (o, &v) in out.iter_mut().zip(from) {
        *o = v;
    }
    out
}

/// How many of its two neighbours each sample is above, less how many it is under.
#[inline]
#[target_feature(enable = "sse4.1")]
fn stands(v: __m128i, sides: [__m128i; 2]) -> __m128i {
    // A mask is less one: that of a neighbour at least as high as the sample, less that of a
    // sample at least as high as the neighbour.
    let [a, b] = sides.map(|side| {
        let larger = _mm_max_epu8(v, side);
        _mm_sub_epi8(_mm_cmpeq_epi8(larger, side), _mm_cmpeq_epi8(larger, v))
    });
    _mm_add_epi8(a, b)
}

/// [`crate::sao::sorted_twin`] of bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sorted(source: &[u8], line: &[u8], [a, b]: [&[u8]; 2]) -> [[i32; 2]; 4] {
    let zero = _mm_setzero_si128();
    let kinds = [-2, -1, 1, 2].map(|kind| _mm_set1_epi8(kind));
    // Samples of each category, less than none; and how much the source and the line come to.
    let mut sums = [[zero; 2]; 4];
    let mut add = |[source, line, a, b]: [&[u8; 16]; 4]| {
        let (source, line) = (load(source), load(line));
        let stand = stands(line, [load(a), load(b)]);
        for ([count, above], kind) in sums.iter_mut().zip(kinds) {
            let mask = _mm_cmpeq_epi8(stand, kind);
            *count = _mm_add_epi8(*count, mask);
            let ours = _mm_sad_epu8(_mm_and_si128(line, mask), zero);
            let theirs = _mm_sad_epu8(_mm_and_si128(source, mask), zero);
            *above = _mm_add_epi32(*above, _mm_sub_epi32(theirs, ours));
        }
    };
    let ((sources, source), (lines, line)) = (source.as_chunks(), line.as_chunks());
    let ((firsts, a), (seconds, b)) = (a.as_chunks(), b.as_chunks());
    for ((source, line), (a, b)) in sources.iter().zip(lines).zip(firsts.iter().zip(seconds)) {
        add([source, line, a, b]);
    }
    if !line.is_empty() {
        // Zeros stand like their neighbours, in no category.
        let [source, line, a, b] = [source, line, a, b].map(padded);
        add([&source, &line, &a, &b]);
    }
    sums.map(|[count, above]| {
        let count = _mm_sad_epu8(_mm_sub_epi8(zero, count), zero);
        [total(count), total(above)]
    })
}

/// [`crate::sao::offset_twin`] of bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn offset(line: &[u8], [a, b]: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    // By how each sample stands, from -2 up.
    let [lowest, low, high, highest] = by.map(|v| v as u8);
    let table = load(&padded(&[lowest, low, 0, high, highest]));
    let (two, middle) = (_mm_set1_epi8(2), _mm_set1_epi8(-128));
    let add = |[line, a, b]: [&[u8; 16]; 3], out: &mut [u8; 16]| {
        let line = load(line);
        let stand = stands(line, [load(a), load(b)]);
        let by = _mm_shuffle_epi8(table, _mm_add_epi8(stand, two));
        // Less 128, so that a sum of signed bytes stops where the samples end.
        let sum = _mm_adds_epi8(_mm_xor_si128(line, middle), by);
        // SAFETY: the array takes the 16 bytes written.
        unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_xor_si128(sum, middle)) };
    };
    let ((lines, line), (outs, out)) = (line.as_chunks(), out.as_chunks_mut());
    let ((firsts, a), (seconds, b)) = (a.as_chunks(), b.as_chunks());
    for ((line, out), (a, b)) in lines.iter().zip(outs).zip(firsts.iter().zip(seconds)) {
        add([line, a, b], out);
    }
    if !line.is_empty() {
        let mut last = [0; 16];
        let [padded_line, a, b] = [line, a, b].map(padded);
        add([&padded_line, &a, &b], &mut last);
        for ((o, &v), _) in out.iter_mut().zip(&last).zip(line) {
            *o = v;
        }
    }
}
