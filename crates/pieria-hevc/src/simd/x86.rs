//! x86-64: SSE4.1, and the SSSE3 below it, checked for at run time.

use std::arch::x86_64::{
    __m128i, _mm_cvtepu8_epi16, _mm_cvtsi32_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si32,
    _mm_cvtsi128_si64, _mm_loadu_si128, _mm_packus_epi16, _mm_set1_epi32, _mm_setzero_si128,
    _mm_storeu_si128, _mm_unpackhi_epi8, _mm_unpackhi_epi16, _mm_unpackhi_epi64, _mm_unpacklo_epi8,
    _mm_unpacklo_epi16, _mm_unpacklo_epi64,
};

use crate::plane::{Part, PartMut, Sample};

mod edge;
mod interp;
mod intra;
mod put;
mod sao;
mod stage;
mod stream;

pub(super) use edge::{chroma_edge, luma_edge};
pub(super) use interp::{across_bytes, across_words, down_bytes, down_words};
pub(super) use intra::angular;
pub(super) use put::{put_plain, put_weighted};
pub(super) use sao::{band_line, edge_line};
pub(super) use stage::{stage, stage_4};
pub(super) use stream::{copy, pairs, raised};

/// Whether the processor has SSE4.1.
#[inline(always)]
pub(super) fn has_sse41() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

/// Eight 16-bit numbers from an array of eight.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(v: &[i16; 8]) -> __m128i {
    // SAFETY: the load reads the 16 bytes of an array of 8 numbers of 2.
    unsafe { _mm_loadu_si128(v.as_ptr().cast::<__m128i>()) }
}

/// Eight 16-bit numbers as an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn unload(v: __m128i) -> [i16; 8] {
    let mut out = [0i16; 8];
    // SAFETY: the store writes the 16 bytes of an array of 8 numbers of 2.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) };
    out
}

/// An 8 by 8 block with its lines and columns swapped.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let (ac, ac1) = (_mm_unpacklo_epi16(a, c), _mm_unpackhi_epi16(a, c));
    let (bd, bd1) = (_mm_unpacklo_epi16(b, d), _mm_unpackhi_epi16(b, d));
    let (eg, eg1) = (_mm_unpacklo_epi16(e, g), _mm_unpackhi_epi16(e, g));
    let (fh, fh1) = (_mm_unpacklo_epi16(f, h), _mm_unpackhi_epi16(f, h));
    let [t0, t1] = [_mm_unpacklo_epi16(ac, bd), _mm_unpackhi_epi16(ac, bd)];
    let [t2, t3] = [_mm_unpacklo_epi16(ac1, bd1), _mm_unpackhi_epi16(ac1, bd1)];
    let [u0, u1] = [_mm_unpacklo_epi16(eg, fh), _mm_unpackhi_epi16(eg, fh)];
    let [u2, u3] = [_mm_unpacklo_epi16(eg1, fh1), _mm_unpackhi_epi16(eg1, fh1)];
    [
        _mm_unpacklo_epi64(t0, u0),
        _mm_unpackhi_epi64(t0, u0),
        _mm_unpacklo_epi64(t1, u1),
        _mm_unpackhi_epi64(t1, u1),
        _mm_unpacklo_epi64(t2, u2),
        _mm_unpackhi_epi64(t2, u2),
        _mm_unpacklo_epi64(t3, u3),
        _mm_unpackhi_epi64(t3, u3),
    ]
}

/// The first eight bytes of `v`, which has as many, and zeros.
#[inline]
#[target_feature(enable = "sse4.1")]
fn half<S: Sample>(v: &[S; 8]) -> __m128i {
    let bytes = match S::part(v) {
        Part::Bytes(b) => b.first_chunk::<8>(),
        Part::Words(_) => None,
    };
    _mm_cvtsi64_si128(bytes.map_or(0, |b| i64::from_le_bytes(*b)))
}

/// Eight samples as 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn wide<S: Sample>(v: &[S; 8]) -> __m128i {
    match S::part(v) {
        Part::Bytes(_) => _mm_cvtepu8_epi16(half(v)),
        Part::Words(w) => w
            .first_chunk::<8>()
            .map_or(_mm_setzero_si128(), |w| load(&w.map(|v| v as i16))),
    }
}

/// Writes eight 16-bit numbers, each in the range of a sample, to `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn narrow<S: Sample>(v: __m128i, to: &mut [S; 8]) {
    match S::part_mut(to) {
        PartMut::Bytes(to) => {
            if let Some(to) = to.first_chunk_mut::<8>() {
                *to = _mm_cvtsi128_si64(_mm_packus_epi16(v, v)).to_le_bytes();
            }
        }
        PartMut::Words(to) => {
            if let Some(to) = to.first_chunk_mut::<8>() {
                *to = unload(v).map(|v| v as u16);
            }
        }
    }
}

/// Four samples as 16-bit numbers in the low half.
#[inline]
#[target_feature(enable = "sse4.1")]
fn four<S: Sample>(v: &[S; 4]) -> __m128i {
    match S::part(v) {
        Part::Bytes(b) => {
            let bytes = b.first_chunk::<4>().map_or(0, |b| i32::from_le_bytes(*b));
            _mm_cvtepu8_epi16(_mm_cvtsi32_si128(bytes))
        }
        Part::Words(_) => {
            let [a, b, c, d] = v.map(|v| v.short() as u16).map(u64::from);
            _mm_cvtsi64_si128((a | b << 16 | c << 32 | d << 48) as i64)
        }
    }
}

/// Writes the four 16-bit numbers in the low half of `v`, each in the range of a sample.
#[inline]
#[target_feature(enable = "sse4.1")]
fn narrow_four<S: Sample>(v: __m128i, to: &mut [S; 4]) {
    match S::part_mut(to) {
        PartMut::Bytes(to) => {
            if let Some(to) = to.first_chunk_mut::<4>() {
                *to = _mm_cvtsi128_si32(_mm_packus_epi16(v, v)).to_le_bytes();
            }
        }
        PartMut::Words(to) => {
            if let Some(to) = to.first_chunk_mut::<4>() {
                let v = _mm_cvtsi128_si64(v) as u64;
                *to = [0, 16, 32, 48].map(|at| (v >> at) as u16);
            }
        }
    }
}

/// Writes the columns `samples` back as eight lines.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put_columns<'a, S: Sample>(samples: &[__m128i; 8], rows: impl Iterator<Item = &'a mut [S; 8]>) {
    let zero = _mm_setzero_si128();
    if let Part::Words(_) = S::part(&[]) {
        for (to, v) in rows.zip(turned(*samples)) {
            narrow(v, to);
        }
        return;
    }
    let mut pairs = [zero; 4];
    for (pair, &[a, b]) in pairs.iter_mut().zip(samples.as_chunks::<2>().0) {
        *pair = _mm_packus_epi16(a, b);
    }
    let mut lines = [zero; 8];
    for (l, v) in lines.as_chunks_mut::<2>().0.iter_mut().zip(swapped(pairs)) {
        *l = [_mm_unpacklo_epi8(v, zero), _mm_unpackhi_epi8(v, zero)];
    }
    for (to, v) in rows.zip(lines) {
        narrow(v, to);
    }
}

/// An 8 by 8 block of bytes, two lines to a register, with its lines and columns swapped: laying
/// the first half of its 64 bytes between those of the second moves the top bit of a byte's
/// place to the bottom, and three times that swaps the three bits of its line and its column.
#[inline]
#[target_feature(enable = "sse4.1")]
fn swapped(mut v: [__m128i; 4]) -> [__m128i; 4] {
    for _ in 0..3 {
        let [a, b, c, d] = v;
        v = [
            _mm_unpacklo_epi8(a, c),
            _mm_unpackhi_epi8(a, c),
            _mm_unpacklo_epi8(b, d),
            _mm_unpackhi_epi8(b, d),
        ];
    }
    v
}

/// A 4 by 4 block, a line in the low half of each register, with its lines and columns swapped.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned_four([a, b, c, d]: [__m128i; 4]) -> [__m128i; 4] {
    let (ac, bd) = (_mm_unpacklo_epi16(a, c), _mm_unpacklo_epi16(b, d));
    let (low, high) = (_mm_unpacklo_epi16(ac, bd), _mm_unpackhi_epi16(ac, bd));
    [
        low,
        _mm_unpackhi_epi64(low, low),
        high,
        _mm_unpackhi_epi64(high, high),
    ]
}

/// `a` and `b` side by side in every pair of 16-bit numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(a: i16, b: i16) -> __m128i {
    _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16)
}

/// Writes the numbers of `low` and then `high` to `out`, as many as it takes: 2, 4, 8 or 16.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put<const L: usize>(out: &mut [i16; L], low: __m128i, high: __m128i) {
    let mut from = [low, high].into_iter();
    let (eights, rest) = out.as_chunks_mut::<8>();
    for (out, v) in eights.iter_mut().zip(from.by_ref()) {
        *out = unload(v);
    }
    let [a, b, c, d, ..] = unload(low);
    match rest {
        [o0, o1, o2, o3] => (*o0, *o1, *o2, *o3) = (a, b, c, d),
        [o0, o1] => (*o0, *o1) = (a, b),
        _ => {}
    }
}

/// The `N` numbers of `line` from `at` on, zeros past its end: a vector takes whole registers,
/// and at a plane's end fewer samples may be left than fill one.
#[inline(always)]
fn first<T: Copy + Default, const N: usize>(line: &[T], at: usize) -> [T; N] {
    let rest = line.get(at..).unwrap_or_default();
    match rest.first_chunk::<N>() {
        Some(a) => *a,
        None => part(rest),
    }
}

/// `rest`, of fewer than `N` numbers, and zeros after them.
#[cold]
fn part<T: Copy + Default, const N: usize>(rest: &[T]) -> [T; N] {
    let mut out = [T::default(); N];
    for (o, &s) in out.iter_mut().zip(rest) {
        *o = s;
    }
    out
}

/// A 16-bit number an interpolation filter reads: a sample of 10 bits, or what the first of
/// two filters left.
pub(super) trait Word: Copy + Default {
    /// Eight of them as signed numbers, which samples of 10 bits are too.
    fn signed(v: [Self; 8]) -> [i16; 8];
}

impl Word for u16 {
    #[inline(always)]
    fn signed(v: [Self; 8]) -> [i16; 8] {
        v.map(|v| v as i16)
    }
}

impl Word for i16 {
    #[inline(always)]
    fn signed(v: [Self; 8]) -> [i16; 8] {
        v
    }
}
