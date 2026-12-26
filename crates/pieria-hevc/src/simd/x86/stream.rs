//! Finished samples written past the processor's caches ([`crate::simd`] says when that is worth
//! it). Other threads see such stores in order only after a fence, which every function here
//! ends with.

use std::arch::x86_64::{
    __m128i, _mm_cvtsi32_si128, _mm_sfence, _mm_sll_epi16, _mm_storeu_si128, _mm_stream_si128,
    _mm_unpackhi_epi16, _mm_unpacklo_epi8, _mm_unpacklo_epi16, _mm_unpacklo_epi64,
};

use super::{half, wide};
use crate::plane::{Part, PartMut, Sample, lines, lines_mut};
use crate::sao::Area;

/// Bytes in a line of the processor's caches.
pub(super) const CACHE_LINE: usize = 64;

/// Stores `v` at `to`, past the caches where `to` lies on a register's place. The caller fences
/// before it returns.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn stream<S: Sample, const N: usize>(to: &mut [S; N], v: __m128i) {
    const { assert!(size_of::<[S; N]>() == 16) };
    let past = to.as_mut_ptr().cast::<__m128i>();
    // Miri doesn't know the instruction.
    if past.is_aligned() && !cfg!(miri) {
        // SAFETY: the store writes the 16 bytes of the array, which starts at a multiple of 16
        // as just checked. Samples are plain numbers, of which any bits make one.
        unsafe { _mm_stream_si128(past, v) };
    } else {
        store(to, v);
    }
}

/// Stores `v` at `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn store<S: Sample, const N: usize>(to: &mut [S; N], v: __m128i) {
    const { assert!(size_of::<[S; N]>() == 16) };
    // SAFETY: the store writes the 16 bytes of the array. Samples are plain numbers, of which
    // any bits make one.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) };
}

/// Orders the stores [`stream`] made before whatever this thread does next.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn fence() {
    // Nor does Miri know this one, and there the stores were ordinary ones.
    if !cfg!(miri) {
        _mm_sfence();
    }
}

/// [`crate::simd::copy`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn copy<S: Sample>(from: &[S], to: &mut [S]) {
    line(from, to);
    fence();
}

/// [`crate::simd::copy_lines`] with SSE4.1, which fences once for all the lines.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn copy_lines<S: Sample>(src: &[S], out: &mut [S], area: Area) {
    let from = lines(src, area.at, area.stride, area.w);
    let to = lines_mut(out, area.to, area.stride, area.w);
    for (from, to) in from.zip(to).take(area.lines) {
        line(from, to);
    }
    fence();
}

/// Copies a line, those of the processor's cache lines it fills whole past the caches: the few
/// samples at its ends share theirs with others, written before or after. The caller fences
/// before it returns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn line<S: Sample>(from: &[S], to: &mut [S]) {
    let shorter = to.len().min(from.len());
    let before = to.as_ptr().addr().wrapping_neg() % CACHE_LINE;
    let bytes = (shorter * size_of::<S>()).saturating_sub(before);
    // The registers that go past the caches, where the line starts on a register's place.
    let past = before / 16..(before + bytes / CACHE_LINE * CACHE_LINE) / 16;
    let done = match (S::part(from), S::part_mut(to)) {
        (Part::Bytes(from), PartMut::Bytes(to)) => {
            let eights = from.as_chunks::<8>().0.as_chunks::<2>().0;
            let to = to.as_chunks_mut::<16>().0;
            for (i, (to, [a, b])) in to.iter_mut().zip(eights).enumerate() {
                let v = _mm_unpacklo_epi64(half(a), half(b));
                if past.contains(&i) {
                    stream(to, v);
                } else {
                    store(to, v);
                }
            }
            shorter / 16 * 16
        }
        (Part::Words(from), PartMut::Words(to)) => {
            let to = to.as_chunks_mut::<8>().0.iter_mut();
            for (i, (to, from)) in to.zip(from.as_chunks().0).enumerate() {
                if past.contains(&i) {
                    stream(to, wide(from));
                } else {
                    store(to, wide(from));
                }
            }
            shorter / 8 * 8
        }
        _ => 0,
    };
    let rest = to.iter_mut().zip(from).skip(done);
    rest.for_each(|(to, &from)| *to = from);
}

/// [`crate::simd::raised`] with SSE4.1, as far as whole registers go: how many numbers it wrote.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn raised(from: &[u16], up: u32, to: &mut [u8]) -> usize {
    let shift = _mm_cvtsi32_si128(up as i32);
    let from = from.as_chunks::<8>().0;
    for (to, from) in to.as_chunks_mut::<16>().0.iter_mut().zip(from) {
        stream(to, _mm_sll_epi16(wide(from), shift));
    }
    fence();
    from.len() * 8
}

/// [`crate::simd::pairs`] with SSE4.1, as far as whole registers go: how many pairs it wrote.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn pairs<S: Sample>(u: &[S], v: &[S], up: u32, to: &mut [u8]) -> usize {
    let shift = _mm_cvtsi32_si128(up as i32);
    let both = u.as_chunks::<8>().0.iter().zip(v.as_chunks::<8>().0);
    let count = both.len() * 8;
    if let Part::Bytes(_) = S::part(u) {
        for (to, (u, v)) in to.as_chunks_mut::<16>().0.iter_mut().zip(both) {
            stream(to, _mm_unpacklo_epi8(half(u), half(v)));
        }
    } else {
        let to = to.as_chunks_mut::<16>().0.as_chunks_mut::<2>().0;
        for ([a, b], (u, v)) in to.iter_mut().zip(both) {
            let [u, v] = [u, v].map(|s| _mm_sll_epi16(wide(s), shift));
            stream(a, _mm_unpacklo_epi16(u, v));
            stream(b, _mm_unpackhi_epi16(u, v));
        }
    }
    fence();
    count
}
