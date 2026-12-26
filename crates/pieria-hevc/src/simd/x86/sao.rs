//! Sample adaptive offset with SSE4.1 ([`crate::simd`] says how it is exact): a register of
//! samples at a time, each one's offset looked up in a table by a shuffle.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_adds_epi8, _mm_adds_epu8, _mm_and_si128,
    _mm_cmpgt_epi8, _mm_cmpgt_epi16, _mm_cvtsi32_si128, _mm_loadu_si128, _mm_max_epi16,
    _mm_min_epi16, _mm_mullo_epi16, _mm_packs_epi16, _mm_set1_epi8, _mm_set1_epi16,
    _mm_setzero_si128, _mm_shuffle_epi8, _mm_srl_epi16, _mm_srli_epi16, _mm_storeu_si128,
    _mm_sub_epi8, _mm_sub_epi16, _mm_xor_si128,
};

use super::stream::{CACHE_LINE, fence, store, stream};
use super::{load, narrow, wide};
use crate::plane::{Part, PartMut, Sample};
use crate::sao::Area;

/// Bytes in a register.
const BYTES: usize = 16;

/// 16-bit samples in one.
const WORDS: usize = 8;

/// Sixteen bytes from an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(v: &[u8; BYTES]) -> __m128i {
    // SAFETY: the load reads the 16 bytes of the array.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// Sixteen bytes to an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put_bytes(to: &mut [u8; BYTES], v: __m128i) {
    // SAFETY: the store writes the 16 bytes of the array.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast::<__m128i>(), v) };
}

/// A table of offsets to look up: as bytes, or if `wide` as 16-bit numbers. An offset is at most
/// 31 either way.
#[inline]
#[target_feature(enable = "sse4.1")]
fn table(offsets: [i16; 5], wide: bool) -> __m128i {
    let [a, b, c, d, e] = offsets;
    let words = load(&[a, b, c, d, e, 0, 0, 0]);
    if wide {
        words
    } else {
        _mm_packs_epi16(words, _mm_setzero_si128())
    }
}

/// The numbers of `table` at the places in the 16-bit lanes of `at`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn look_up(table: __m128i, at: __m128i) -> __m128i {
    // The two bytes of the number at place n are 2 * n and 2 * n + 1.
    let bytes = _mm_add_epi16(
        _mm_mullo_epi16(at, _mm_set1_epi16(0x0202)),
        _mm_set1_epi16(0x0100),
    );
    _mm_shuffle_epi8(table, bytes)
}

/// `v` with `offset` added, clipped to `most`, in 16-bit lanes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn moved(v: __m128i, offset: __m128i, most: __m128i) -> __m128i {
    let v = _mm_max_epi16(_mm_add_epi16(v, offset), _mm_setzero_si128());
    _mm_min_epi16(v, most)
}

/// Sixteen bytes `s` whose neighbours are `a` and `b`, offset by `table` and less 128, as `half`
/// takes off.
#[inline]
#[target_feature(enable = "sse4.1")]
fn edge_bytes([s, a, b]: [&[u8; BYTES]; 3], table: __m128i, half: __m128i) -> __m128i {
    // Bytes less 128, which signed comparisons and saturation take in their order.
    let v = _mm_xor_si128(load_bytes(s), half);
    let a = _mm_xor_si128(load_bytes(a), half);
    let b = _mm_xor_si128(load_bytes(b), half);
    // A comparison that holds is -1.
    let above = _mm_add_epi8(_mm_cmpgt_epi8(v, a), _mm_cmpgt_epi8(v, b));
    let below = _mm_add_epi8(_mm_cmpgt_epi8(a, v), _mm_cmpgt_epi8(b, v));
    let kind = _mm_add_epi8(_mm_sub_epi8(below, above), _mm_set1_epi8(2));
    _mm_adds_epi8(v, _mm_shuffle_epi8(table, kind))
}

/// Eight 16-bit samples `s` whose neighbours are `a` and `b`, offset by `table`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn edge_words(near: [&[u16; WORDS]; 3], table: __m128i, most: __m128i) -> __m128i {
    let [v, a, b] = near.map(|l| wide(l));
    let above = _mm_add_epi16(_mm_cmpgt_epi16(v, a), _mm_cmpgt_epi16(v, b));
    let below = _mm_add_epi16(_mm_cmpgt_epi16(a, v), _mm_cmpgt_epi16(b, v));
    let kind = _mm_add_epi16(_mm_sub_epi16(below, above), _mm_set1_epi16(2));
    moved(v, look_up(table, kind), most)
}

/// What the samples of an edge offset are worked out with.
#[derive(Clone, Copy)]
struct Edge {
    /// The offsets, for bytes or for 16-bit samples.
    table: __m128i,
    /// 128 in every byte, or the most a 16-bit sample may be.
    bound: __m128i,
}

impl Edge {
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn new<S: Sample>([valley, up, down, peak]: [i16; 4], most: i16) -> Self {
        let words = size_of::<S>() == 2;
        Self {
            table: table([valley, up, 0, down, peak], words),
            bound: if words {
                _mm_set1_epi16(most)
            } else {
                _mm_set1_epi8(-128)
            },
        }
    }
}

/// [`crate::simd::edge_line`] with SSE4.1; false, with nothing done, for a line shorter than a
/// register or lines of other lengths.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn edge_line<S: Sample>(
    near: [&[S]; 3],
    out: &mut [S],
    offsets: [i16; 4],
    most: i16,
) -> bool {
    edge::<S, false>(near, out, Edge::new::<S>(offsets, most))
}

/// [`crate::simd::edge_lines`] with SSE4.1; false, with nothing done, for lines shorter than a
/// register.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn edge_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    away: [isize; 2],
    offsets: [i16; 4],
    most: i16,
) -> bool {
    if area.w * size_of::<S>() < BYTES {
        return false;
    }
    let by = Edge::new::<S>(offsets, most);
    // Lines that fill cache lines whole, as those inside a picture mostly do, go past the caches
    // like the samples copied beside them ([`super::stream`]).
    let place = out.get(area.to..).map_or(1, |o| o.as_ptr().addr());
    let bytes = (area.w | area.stride) * size_of::<S>();
    let past = (place | bytes).is_multiple_of(CACHE_LINE);
    for line in 0..area.lines {
        if let Some((near, out)) = area.line(line, src, out, away) {
            if past {
                edge::<S, true>(near, out, by);
            } else {
                edge::<S, false>(near, out, by);
            }
        }
    }
    if past {
        fence();
    }
    true
}

/// Stores `v` at `to`, past the caches if `PAST`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put<S: Sample, const N: usize, const PAST: bool>(to: &mut [S; N], v: __m128i) {
    if PAST {
        stream(to, v);
    } else {
        store(to, v);
    }
}

/// A line of [`edge_line`]. Whole registers go first, and then the line's last one, some of whose
/// samples may have gone already. If `PAST`, the whole ones go past the caches, for which the
/// caller fences before it returns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn edge<S: Sample, const PAST: bool>([s, n0, n1]: [&[S]; 3], out: &mut [S], by: Edge) -> bool {
    let Edge { table, bound } = by;
    let len = s.len();
    if n0.len() != len || n1.len() != len || out.len() != len {
        return false;
    }
    match (S::part(s), S::part(n0), S::part(n1), S::part_mut(out)) {
        (Part::Bytes(s), Part::Bytes(a), Part::Bytes(b), PartMut::Bytes(out)) => {
            let ends = [s.last_chunk(), a.last_chunk(), b.last_chunk()];
            let [Some(s_end), Some(a_end), Some(b_end)] = ends else {
                return false;
            };
            let near = s.as_chunks().0.iter().zip(a.as_chunks().0);
            let near = near.zip(b.as_chunks().0);
            for (((s, a), b), to) in near.zip(out.as_chunks_mut().0) {
                let v = edge_bytes([s, a, b], table, bound);
                put::<u8, BYTES, PAST>(to, _mm_xor_si128(v, bound));
            }
            if !len.is_multiple_of(BYTES)
                && let Some(to) = out.last_chunk_mut()
            {
                let v = edge_bytes([s_end, a_end, b_end], table, bound);
                put_bytes(to, _mm_xor_si128(v, bound));
            }
        }
        (Part::Words(s), Part::Words(a), Part::Words(b), PartMut::Words(out)) => {
            let ends = [s.last_chunk(), a.last_chunk(), b.last_chunk()];
            let [Some(s_end), Some(a_end), Some(b_end)] = ends else {
                return false;
            };
            let near = s.as_chunks().0.iter().zip(a.as_chunks().0);
            let near = near.zip(b.as_chunks().0);
            for (((s, a), b), to) in near.zip(out.as_chunks_mut().0) {
                put::<u16, WORDS, PAST>(to, edge_words([s, a, b], table, bound));
            }
            if !len.is_multiple_of(WORDS)
                && let Some(to) = out.last_chunk_mut()
            {
                narrow(edge_words([s_end, a_end, b_end], table, bound), to);
            }
        }
        _ => return false,
    }
    true
}

/// [`crate::simd::band_line`] with SSE4.1; false, with nothing done, for a line shorter than a
/// register or lines of two lengths. It goes as [`edge_line`] does.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn band_line<S: Sample>(
    s: &[S],
    out: &mut [S],
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) -> bool {
    let len = s.len();
    if out.len() != len {
        return false;
    }
    let [o0, o1, o2, o3] = offsets;
    let offsets = [o0, o1, o2, o3, 0];
    match (S::part(s), S::part_mut(out)) {
        (Part::Bytes(s), PartMut::Bytes(out)) => {
            let Some(end) = s.last_chunk() else {
                return false;
            };
            let (table, first) = (table(offsets, false), _mm_set1_epi8(position as i8));
            let last = _mm_set1_epi8(31);
            let (half, past) = (_mm_set1_epi8(-128), _mm_set1_epi8(0x70));
            let offset = |s: &[u8; BYTES]| {
                let v = load_bytes(s);
                let band = _mm_and_si128(_mm_srli_epi16::<3>(v), last);
                let band = _mm_and_si128(_mm_sub_epi8(band, first), last);
                // Past 15 the top bit is set, for which a shuffle gives 0.
                let offset = _mm_shuffle_epi8(table, _mm_adds_epu8(band, past));
                let v = _mm_adds_epi8(_mm_xor_si128(v, half), offset);
                _mm_xor_si128(v, half)
            };
            for (s, to) in s.as_chunks().0.iter().zip(out.as_chunks_mut().0) {
                put_bytes(to, offset(s));
            }
            if !len.is_multiple_of(BYTES)
                && let Some(to) = out.last_chunk_mut()
            {
                put_bytes(to, offset(end));
            }
        }
        (Part::Words(s), PartMut::Words(out)) => {
            let Some(end) = s.last_chunk() else {
                return false;
            };
            let (table, first) = (table(offsets, true), _mm_set1_epi16(i16::from(position)));
            let last = _mm_set1_epi16(31);
            let shift = _mm_cvtsi32_si128(bit_depth as i32 - 5);
            let most = _mm_set1_epi16((1 << bit_depth) - 1);
            let four = _mm_set1_epi16(4);
            let offset = |s: &[u16; WORDS]| {
                let v = wide(s);
                let band = _mm_sub_epi16(_mm_srl_epi16(v, shift), first);
                // The table's fifth offset is 0, for every other band.
                let band = _mm_min_epi16(_mm_and_si128(band, last), four);
                moved(v, look_up(table, band), most)
            };
            for (s, to) in s.as_chunks().0.iter().zip(out.as_chunks_mut().0) {
                narrow(offset(s), to);
            }
            if !len.is_multiple_of(WORDS)
                && let Some(to) = out.last_chunk_mut()
            {
                narrow(offset(end), to);
            }
        }
        _ => return false,
    }
    true
}
