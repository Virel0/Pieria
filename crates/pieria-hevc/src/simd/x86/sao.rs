//! Sample adaptive offset with SSE4.1 ([`crate::simd`] says how it is exact): a register of
//! samples at a time, each one's offset looked up in a table by a shuffle.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_adds_epi8, _mm_adds_epu8, _mm_and_si128,
    _mm_cmpgt_epi8, _mm_cmpgt_epi16, _mm_cvtsi32_si128, _mm_loadu_si128, _mm_max_epi16,
    _mm_min_epi16, _mm_mullo_epi16, _mm_packs_epi16, _mm_set1_epi8, _mm_set1_epi16,
    _mm_setzero_si128, _mm_shuffle_epi8, _mm_srl_epi16, _mm_srli_epi16, _mm_storeu_si128,
    _mm_sub_epi8, _mm_sub_epi16, _mm_xor_si128,
};

use super::{load, unload};
use crate::plane::{Part, PartMut, Sample};

/// Bytes in a register.
const BYTES: usize = 16;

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

/// Where registers of `each` samples start in a line of `len`: one after another, and a last one
/// that ends with the line, some of whose samples are the one before's too.
#[inline(always)]
fn starts(len: usize, each: usize) -> impl Iterator<Item = usize> {
    let last = len.saturating_sub(each);
    (0..last).step_by(each).chain(std::iter::once(last))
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

/// [`crate::simd::edge_line`] with SSE4.1; false, with nothing done, for a line shorter than a
/// register or lines of other lengths.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn edge_line<S: Sample>(
    [s, n0, n1]: [&[S]; 3],
    out: &mut [S],
    [valley, up, down, peak]: [i16; 4],
    most: i16,
) -> bool {
    let len = s.len();
    if size_of_val(s) < BYTES || [n0.len(), n1.len(), out.len()] != [len; 3] {
        return false;
    }
    let offsets = [valley, up, 0, down, peak];
    match (S::part(s), S::part(n0), S::part(n1), S::part_mut(out)) {
        (Part::Bytes(s), Part::Bytes(n0), Part::Bytes(n1), PartMut::Bytes(out)) => {
            let (table, two) = (table(offsets, false), _mm_set1_epi8(2));
            // Bytes less 128, which signed comparisons and saturation take in their order.
            let half = _mm_set1_epi8(-128);
            for at in starts(len, BYTES) {
                let eight = [s, n0, n1].map(|l| l.get(at..).and_then(|l| l.first_chunk()));
                let to = out.get_mut(at..).and_then(|l| l.first_chunk_mut());
                if let ([Some(s), Some(a), Some(b)], Some(to)) = (eight, to) {
                    let v = _mm_xor_si128(load_bytes(s), half);
                    let a = _mm_xor_si128(load_bytes(a), half);
                    let b = _mm_xor_si128(load_bytes(b), half);
                    // A comparison that holds is -1.
                    let above = _mm_add_epi8(_mm_cmpgt_epi8(v, a), _mm_cmpgt_epi8(v, b));
                    let below = _mm_add_epi8(_mm_cmpgt_epi8(a, v), _mm_cmpgt_epi8(b, v));
                    let kind = _mm_add_epi8(_mm_sub_epi8(below, above), two);
                    let v = _mm_adds_epi8(v, _mm_shuffle_epi8(table, kind));
                    put_bytes(to, _mm_xor_si128(v, half));
                }
            }
        }
        (Part::Words(s), Part::Words(n0), Part::Words(n1), PartMut::Words(out)) => {
            let (table, two) = (table(offsets, true), _mm_set1_epi16(2));
            let most = _mm_set1_epi16(most);
            for at in starts(len, BYTES / 2) {
                let eight = [s, n0, n1].map(|l| l.get(at..).and_then(|l| l.first_chunk::<8>()));
                let to = out.get_mut(at..).and_then(|l| l.first_chunk_mut());
                if let ([Some(s), Some(a), Some(b)], Some(to)) = (eight, to) {
                    let [v, a, b] = [s, a, b].map(|l| load(&l.map(|v| v as i16)));
                    let above = _mm_add_epi16(_mm_cmpgt_epi16(v, a), _mm_cmpgt_epi16(v, b));
                    let below = _mm_add_epi16(_mm_cmpgt_epi16(a, v), _mm_cmpgt_epi16(b, v));
                    let kind = _mm_add_epi16(_mm_sub_epi16(below, above), two);
                    *to = unload(moved(v, look_up(table, kind), most)).map(|v| v as u16);
                }
            }
        }
        _ => return false,
    }
    true
}

/// [`crate::simd::band_line`] with SSE4.1; false, with nothing done, for a line shorter than a
/// register or lines of two lengths.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn band_line<S: Sample>(
    s: &[S],
    out: &mut [S],
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) -> bool {
    let len = s.len();
    if size_of_val(s) < BYTES || out.len() != len {
        return false;
    }
    let [o0, o1, o2, o3] = offsets;
    let offsets = [o0, o1, o2, o3, 0];
    let last = _mm_set1_epi8(31);
    match (S::part(s), S::part_mut(out)) {
        (Part::Bytes(s), PartMut::Bytes(out)) => {
            let (table, first) = (table(offsets, false), _mm_set1_epi8(position as i8));
            let (half, past) = (_mm_set1_epi8(-128), _mm_set1_epi8(0x70));
            for at in starts(len, BYTES) {
                let (from, to) = (s.get(at..), out.get_mut(at..));
                if let (Some(s), Some(to)) = (
                    from.and_then(|l| l.first_chunk()),
                    to.and_then(|l| l.first_chunk_mut()),
                ) {
                    let v = load_bytes(s);
                    let band = _mm_and_si128(_mm_srli_epi16::<3>(v), last);
                    let band = _mm_and_si128(_mm_sub_epi8(band, first), last);
                    // Past 15 the top bit is set, for which a shuffle gives 0.
                    let offset = _mm_shuffle_epi8(table, _mm_adds_epu8(band, past));
                    let v = _mm_adds_epi8(_mm_xor_si128(v, half), offset);
                    put_bytes(to, _mm_xor_si128(v, half));
                }
            }
        }
        (Part::Words(s), PartMut::Words(out)) => {
            let (table, first) = (table(offsets, true), _mm_set1_epi16(i16::from(position)));
            let last = _mm_set1_epi16(31);
            let shift = _mm_cvtsi32_si128(bit_depth as i32 - 5);
            let most = _mm_set1_epi16((1 << bit_depth) - 1);
            let four = _mm_set1_epi16(4);
            for at in starts(len, BYTES / 2) {
                let (from, to) = (s.get(at..), out.get_mut(at..));
                if let (Some(s), Some(to)) = (
                    from.and_then(|l| l.first_chunk::<8>()),
                    to.and_then(|l| l.first_chunk_mut()),
                ) {
                    let v = load(&s.map(|v| v as i16));
                    let band = _mm_sub_epi16(_mm_srl_epi16(v, shift), first);
                    // The table's fifth offset is 0, for every other band.
                    let band = _mm_min_epi16(_mm_and_si128(band, last), four);
                    *to = unload(moved(v, look_up(table, band), most)).map(|v| v as u16);
                }
            }
        }
        _ => return false,
    }
    true
}
