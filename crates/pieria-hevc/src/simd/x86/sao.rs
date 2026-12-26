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
use crate::plane::{Part, PartMut, Sample, lines, lines_mut};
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
    let past = goes_past(out, area);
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

/// Whether the lines of `area` in `out` go past the caches, as the samples copied beside them do
/// ([`super::stream`]): those that fill cache lines whole, which most inside a picture do.
fn goes_past<S: Sample>(out: &[S], area: Area) -> bool {
    let place = out.get(area.to..).map_or(1, |o| o.as_ptr().addr());
    let bytes = (area.w | area.stride) * size_of::<S>();
    (place | bytes).is_multiple_of(CACHE_LINE)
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

/// What the samples of a band offset are worked out with, in 8-bit lanes or, for 16-bit samples,
/// lanes of 16.
#[derive(Clone, Copy)]
struct Band {
    /// The offsets, for bytes or for 16-bit samples, the fifth 0.
    table: __m128i,
    /// The first band that has one.
    first: __m128i,
    /// By how much a 16-bit sample is shifted down to its band.
    shift: __m128i,
    /// 128 in every byte, or the most a 16-bit sample may be.
    bound: __m128i,
}

impl Band {
    /// Sixteen bytes offset.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn bytes(&self, s: &[u8; BYTES]) -> __m128i {
        let last = _mm_set1_epi8(31);
        let v = load_bytes(s);
        let band = _mm_and_si128(_mm_srli_epi16::<3>(v), last);
        let band = _mm_and_si128(_mm_sub_epi8(band, self.first), last);
        // Past 15 the top bit is set, for which a shuffle gives 0.
        let offset = _mm_shuffle_epi8(self.table, _mm_adds_epu8(band, _mm_set1_epi8(0x70)));
        let v = _mm_adds_epi8(_mm_xor_si128(v, self.bound), offset);
        _mm_xor_si128(v, self.bound)
    }

    /// Eight 16-bit samples offset.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn words(&self, s: &[u16; WORDS]) -> __m128i {
        let v = wide(s);
        let band = _mm_sub_epi16(_mm_srl_epi16(v, self.shift), self.first);
        // The table's fifth offset is 0, for every other band.
        let band = _mm_and_si128(band, _mm_set1_epi16(31));
        let band = _mm_min_epi16(band, _mm_set1_epi16(4));
        moved(v, look_up(self.table, band), self.bound)
    }
}

/// [`crate::simd::band_lines`] with SSE4.1; false, with nothing done, for lines shorter than a
/// register. It goes as [`edge_lines`] does.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn band_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    position: u8,
    [o0, o1, o2, o3]: [i16; 4],
    bit_depth: u32,
) -> bool {
    if area.w * size_of::<S>() < BYTES {
        return false;
    }
    let words = size_of::<S>() == 2;
    let by = Band {
        table: table([o0, o1, o2, o3, 0], words),
        first: if words {
            _mm_set1_epi16(i16::from(position))
        } else {
            _mm_set1_epi8(position as i8)
        },
        shift: _mm_cvtsi32_si128(bit_depth as i32 - 5),
        bound: if words {
            _mm_set1_epi16((1 << bit_depth) - 1)
        } else {
            _mm_set1_epi8(-128)
        },
    };
    let past = goes_past(out, area);
    let to = lines_mut(out, area.to, area.stride, area.w);
    let from = lines(src, area.at, area.stride, area.w);
    for (out, s) in to.zip(from).take(area.lines) {
        if past {
            band::<S, true>(s, out, by);
        } else {
            band::<S, false>(s, out, by);
        }
    }
    if past {
        fence();
    }
    true
}

/// A line of [`band_lines`], as [`edge`] is one of [`edge_lines`].
#[inline]
#[target_feature(enable = "sse4.1")]
fn band<S: Sample, const PAST: bool>(s: &[S], out: &mut [S], by: Band) {
    let len = s.len();
    match (S::part(s), S::part_mut(out)) {
        (Part::Bytes(s), PartMut::Bytes(out)) => {
            for (s, to) in s.as_chunks().0.iter().zip(out.as_chunks_mut().0) {
                put::<u8, BYTES, PAST>(to, by.bytes(s));
            }
            if !len.is_multiple_of(BYTES)
                && let (Some(s), Some(to)) = (s.last_chunk(), out.last_chunk_mut())
            {
                put_bytes(to, by.bytes(s));
            }
        }
        (Part::Words(s), PartMut::Words(out)) => {
            for (s, to) in s.as_chunks().0.iter().zip(out.as_chunks_mut().0) {
                put::<u16, WORDS, PAST>(to, by.words(s));
            }
            if !len.is_multiple_of(WORDS)
                && let (Some(s), Some(to)) = (s.last_chunk(), out.last_chunk_mut())
            {
                narrow(by.words(s), to);
            }
        }
        _ => {}
    }
}
