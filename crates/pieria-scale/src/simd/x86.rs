//! x86-64: SSE4.1, checked for at run time.

use std::arch::x86_64::{
    __m128, __m128i, _mm_add_epi32, _mm_add_ps, _mm_castps_si128, _mm_cvtepu8_epi16,
    _mm_cvtsi32_si128, _mm_div_ps, _mm_hadd_epi32, _mm_loadl_epi64, _mm_loadu_ps, _mm_loadu_si128,
    _mm_madd_epi16, _mm_max_ps, _mm_min_epi32, _mm_min_epu16, _mm_min_ps, _mm_mul_ps,
    _mm_packs_epi32, _mm_packus_epi16, _mm_packus_epi32, _mm_set1_epi16, _mm_set1_epi32,
    _mm_set1_ps, _mm_setzero_ps, _mm_setzero_si128, _mm_shuffle_epi8, _mm_sra_epi32,
    _mm_srai_epi32, _mm_srl_epi16, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi32, _mm_sub_ps,
    _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use crate::plain::{self, LEAST, Mix};
use crate::taps::{Four, MOST, PAD, PAIRS, Taps};
use crate::tone::{Lanes, Light, PLACE, Sdr, TOP};

/// Calls a function compiled for SSE4.1.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of SSE4.1, which only
        // `super::level` and `super::sets` make, after `is_x86_feature_detected!("sse4.1")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`plain::down`].
pub(super) fn down(rows: &[&[u8]], weights: &[i16], depth: u8, out: &mut [i16]) {
    match depth {
        8 => checked!(down_with::<8>(rows, weights, out)),
        10 => checked!(down_with::<10>(rows, weights, out)),
        12 => checked!(down_with::<12>(rows, weights, out)),
        _ => plain::down(0, rows, weights, depth, out),
    }
}

/// [`plain::across`].
pub(super) fn across(row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    checked!(across_eight(row, taps, bias, out));
}

/// [`plain::across_deep`].
pub(super) fn across_deep(row: &[i16], taps: &Taps, out: &mut [i16]) {
    checked!(across_fourteen(row, taps, out));
}

/// [`plain::mix`].
pub(super) fn mix(rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    checked!(mix_with(rows, by, out));
}

/// [`plain::places`].
pub(super) fn places(samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    checked!(places_with(samples, by, out));
}

/// [`plain::sdr`].
pub(super) fn sdr(
    rgb: &[Lanes<f32>; 3],
    grey: (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    out: &mut [Lanes<u16>; 3],
) {
    checked!(sdr_with(rgb, grey, light, out));
}

/// Eight samples of `row` from the one at `x` on, in 16 bits each: zeros where it doesn't hold
/// them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn samples<const DEPTH: u8>(row: &[u8], x: usize) -> __m128i {
    if DEPTH > 8 {
        return match row.get(2 * x..).and_then(<[u8]>::first_chunk::<16>) {
            Some(s) => {
                // SAFETY: the array holds the 16 bytes read.
                let s = unsafe { _mm_loadu_si128(s.as_ptr().cast()) };
                _mm_srl_epi16(s, _mm_cvtsi32_si128(16 - i32::from(DEPTH)))
            }
            None => _mm_setzero_si128(),
        };
    }
    match row.get(x..).and_then(<[u8]>::first_chunk::<8>) {
        // SAFETY: the array holds the 8 bytes read.
        Some(s) => _mm_cvtepu8_epi16(unsafe { _mm_loadl_epi64(s.as_ptr().cast()) }),
        None => _mm_setzero_si128(),
    }
}

/// Eight values of `row` from the one at `x` on, zeros where it doesn't hold them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight(row: &[i16], x: usize) -> __m128i {
    match row.get(x..).and_then(<[i16]>::first_chunk::<8>) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { _mm_loadu_si128(s.as_ptr().cast()) },
        None => _mm_setzero_si128(),
    }
}

/// Two weights as one 32-bit number, as every pair of lanes takes them.
fn both([a, b]: [i16; 2]) -> i32 {
    i32::from(a) & 0xFFFF | i32::from(b) << 16
}

#[target_feature(enable = "sse4.1")]
fn down_with<const DEPTH: u8>(rows: &[&[u8]], weights: &[i16], out: &mut [i16]) {
    // The usual numbers of rows each in a loop of its own.
    match rows.len() {
        2 => down_of::<DEPTH, 2>(rows, weights, out),
        4 => down_of::<DEPTH, 4>(rows, weights, out),
        6 => down_of::<DEPTH, 6>(rows, weights, out),
        8 => down_of::<DEPTH, 8>(rows, weights, out),
        _ => down_of::<DEPTH, MOST>(rows, weights, out),
    }
}

/// [`plain::down`] of at most `N` rows.
#[target_feature(enable = "sse4.1")]
fn down_of<const DEPTH: u8, const N: usize>(rows: &[&[u8]], weights: &[i16], out: &mut [i16]) {
    let shift = i32::from(DEPTH);
    let (half, drop) = (_mm_set1_epi32(1 << (shift - 1)), _mm_cvtsi32_si128(shift));
    let mut pairs = [([&[][..]; 2], _mm_setzero_si128()); MOST / 2];
    let count = N.min(rows.len()).div_ceil(2);
    for (pair, (rows, by)) in pairs.iter_mut().zip(rows.chunks(2).zip(weights.chunks(2))) {
        let (a, b) = (rows.first(), rows.get(1).or(rows.first()));
        let by = [by.first(), by.get(1)].map(|w| w.copied().unwrap_or(0));
        *pair = (
            [a, b].map(|r| r.copied().unwrap_or_default()),
            _mm_set1_epi32(both(by)),
        );
    }
    let pairs = pairs.get(..count).unwrap_or_default();
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    for (n, block) in blocks.iter_mut().enumerate() {
        let (mut low, mut high) = (half, half);
        for ([a, b], by) in pairs {
            let (a, b) = (samples::<DEPTH>(a, 8 * n), samples::<DEPTH>(b, 8 * n));
            low = _mm_add_epi32(low, _mm_madd_epi16(_mm_unpacklo_epi16(a, b), *by));
            high = _mm_add_epi32(high, _mm_madd_epi16(_mm_unpackhi_epi16(a, b), *by));
        }
        let row = _mm_packs_epi32(_mm_sra_epi32(low, drop), _mm_sra_epi32(high, drop));
        // SAFETY: the array has the 16 bytes written.
        unsafe { _mm_storeu_si128(block.as_mut_ptr().cast(), row) };
    }
    if !rest.is_empty() {
        plain::down(done, rows, weights, DEPTH, out);
    }
}

#[target_feature(enable = "sse4.1")]
fn across_eight(row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    across_with(row, taps, bias, blocks, |block, sums| store(block, sums));
    if !rest.is_empty() {
        plain::across(done, row, taps, bias, out);
    }
}

#[target_feature(enable = "sse4.1")]
fn across_fourteen(row: &[i16], taps: &Taps, out: &mut [i16]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    across_with(row, taps, plain::ONE / 2, blocks, |block, [low, high]| {
        let [low, high] = [low, high].map(|s| _mm_srai_epi32::<{ plain::SAMPLE }>(s));
        // SAFETY: the array has the 16 bytes written.
        unsafe { _mm_storeu_si128(block.as_mut_ptr().cast(), _mm_packs_epi32(low, high)) };
    });
    if !rest.is_empty() {
        plain::across_deep(done, row, taps, out);
    }
}

/// Puts the sums of each eight output samples, `bias` added, in `blocks` with `put`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn across_with<T>(
    row: &[i16],
    taps: &Taps,
    bias: i32,
    blocks: &mut [[T; 8]],
    put: impl Fn(&mut [T; 8], [__m128i; 2]),
) {
    let bias_4 = _mm_set1_epi32(bias);
    if taps.each() == 1 {
        let by = _mm_set1_epi32(both([taps.at(0).1.first().copied().unwrap_or(0), 0]));
        let zero = _mm_setzero_si128();
        for (n, block) in blocks.iter_mut().enumerate() {
            let v = eight(row, PAD + 8 * n);
            let low = _mm_madd_epi16(_mm_unpacklo_epi16(v, zero), by);
            let high = _mm_madd_epi16(_mm_unpackhi_epi16(v, zero), by);
            put(block, [low, high].map(|s| _mm_add_epi32(s, bias_4)));
        }
    } else if !taps.fours().is_empty() {
        let (pairs, _) = taps.fours().as_chunks::<2>();
        for (block, fours) in blocks.iter_mut().zip(pairs) {
            let sums = match taps.each() {
                2 => fours.each_ref().map(|f| close::<1>(row, f)),
                4 => fours.each_ref().map(|f| close::<2>(row, f)),
                6 => fours.each_ref().map(|f| close::<3>(row, f)),
                _ => fours.each_ref().map(|f| close::<PAIRS>(row, f)),
            };
            put(block, sums.map(|s| _mm_add_epi32(s, bias_4)));
        }
    } else {
        let mut each = taps.padded();
        for block in blocks {
            let low = _mm_add_epi32(four(row, &mut each), bias_4);
            put(block, [low, _mm_add_epi32(four(row, &mut each), bias_4)]);
        }
    }
}

#[target_feature(enable = "sse4.1")]
fn mix_with(rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    let [a, b, c] = by.by;
    let (first, last) = (_mm_set1_epi32(both([a, b])), _mm_set1_epi32(both([c, 0])));
    let bias = _mm_set1_epi32(by.bias);
    for (n, block) in blocks.iter_mut().enumerate() {
        let [a, b, c] = rows.map(|row| eight(row, 8 * n));
        let low = [_mm_unpacklo_epi16(a, b), _mm_unpacklo_epi16(c, c)];
        let high = [_mm_unpackhi_epi16(a, b), _mm_unpackhi_epi16(c, c)];
        let sums = [low, high].map(|[ab, c]| {
            let sum = _mm_add_epi32(_mm_madd_epi16(ab, first), _mm_madd_epi16(c, last));
            _mm_add_epi32(sum, bias)
        });
        store(block, sums);
    }
    if !rest.is_empty() {
        plain::mix(done, rows, by, out);
    }
}

/// Eight sums, shifted and held to 8 bits, into `block`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(block: &mut [u8; 8], [low, high]: [__m128i; 2]) {
    let drop = _mm_cvtsi32_si128(plain::ACROSS);
    let packed = _mm_packs_epi32(_mm_sra_epi32(low, drop), _mm_sra_epi32(high, drop));
    let packed = _mm_packus_epi16(packed, packed);
    // SAFETY: the array has the 8 bytes written.
    unsafe { _mm_storel_epi64(block.as_mut_ptr().cast(), packed) };
}

/// The sums of the samples of `four`, each of `N` pairs of taps.
#[inline]
#[target_feature(enable = "sse4.1")]
fn close<const N: usize>(row: &[i16], four: &Four) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    let places = unsafe { _mm_loadu_si128(four.places.as_ptr().cast()) };
    let mut sum = _mm_setzero_si128();
    let row = row.get(four.first..).unwrap_or_default();
    let Some(row) = row.get(..8 + 2 * (PAIRS - 1)) else {
        return sum;
    };
    for (n, by) in four.weights.iter().enumerate().take(N) {
        let samples = _mm_shuffle_epi8(eight(row, 2 * n), places);
        sum = _mm_add_epi32(sum, _mm_madd_epi16(samples, eight(by, 0)));
    }
    sum
}

/// The sums of the next four samples of `each`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn four<'t>(row: &[i16], each: &mut impl Iterator<Item = (usize, &'t [i16])>) -> __m128i {
    let mut one = || {
        let (first, weights) = each.next().unwrap_or_default();
        let mut sum = _mm_setzero_si128();
        for n in (0..weights.len()).step_by(8) {
            sum = _mm_add_epi32(
                sum,
                _mm_madd_epi16(eight(row, first + n), eight(weights, n)),
            );
        }
        sum
    };
    let [a, b, c, d] = [one(), one(), one(), one()];
    _mm_hadd_epi32(_mm_hadd_epi32(a, b), _mm_hadd_epi32(c, d))
}

#[target_feature(enable = "sse4.1")]
fn places_with(samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    let [a, b, c] = by.by;
    let (first, last) = (_mm_set1_epi32(both([a, b])), _mm_set1_epi32(both([c, 0])));
    let (bias, top) = (_mm_set1_epi32(by.bias), _mm_set1_epi16(TOP as i16));
    let (blocks, _) = out.as_chunks_mut::<8>();
    for (n, block) in blocks.iter_mut().enumerate() {
        let [a, b, c] = samples.each_ref().map(|row| eight(row, 8 * n));
        let low = [_mm_unpacklo_epi16(a, b), _mm_unpacklo_epi16(c, c)];
        let high = [_mm_unpackhi_epi16(a, b), _mm_unpackhi_epi16(c, c)];
        let [low, high] = [low, high].map(|[ab, c]| {
            let sum = _mm_add_epi32(_mm_madd_epi16(ab, first), _mm_madd_epi16(c, last));
            _mm_srai_epi32::<PLACE>(_mm_add_epi32(sum, bias))
        });
        let places = _mm_min_epu16(_mm_packus_epi32(low, high), top);
        // SAFETY: the array has the 16 bytes written.
        unsafe { _mm_storeu_si128(block.as_mut_ptr().cast(), places) };
    }
}

/// Four values of `row`, the `n`th four.
#[inline]
#[target_feature(enable = "sse4.1")]
fn floats(row: &Lanes<f32>, n: usize) -> __m128 {
    match row.as_chunks::<4>().0.get(n) {
        // SAFETY: the array holds the 16 bytes read.
        Some(four) => unsafe { _mm_loadu_ps(four.as_ptr()) },
        None => _mm_setzero_ps(),
    }
}

/// Puts the places of `values` in `out`, by `DROP`, the bits dropped, and the first place and the
/// last.
#[inline]
#[target_feature(enable = "sse4.1")]
fn placed<const DROP: i32>(values: __m128, [first, last]: [i32; 2], out: &mut [u16; 4]) {
    let places = _mm_srai_epi32::<DROP>(_mm_castps_si128(values));
    let places = _mm_sub_epi32(places, _mm_set1_epi32(first));
    let places = _mm_min_epi32(places, _mm_set1_epi32(last));
    // SAFETY: the array has the 8 bytes written.
    unsafe { _mm_storel_epi64(out.as_mut_ptr().cast(), _mm_packus_epi32(places, places)) };
}

#[target_feature(enable = "sse4.1")]
fn sdr_with(
    rgb: &[Lanes<f32>; 3],
    (luminance, lines): (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    out: &mut [Lanes<u16>; 3],
) {
    let (one, least) = (_mm_set1_ps(1.0), _mm_set1_ps(LEAST));
    let apart = light.apart.map(|by| by.map(|k| _mm_set1_ps(k)));
    let [to_r, to_g, to_b] = out.each_mut().map(|c| c.as_chunks_mut::<4>().0);
    for (n, ((to_r, to_g), to_b)) in to_r.iter_mut().zip(to_g).zip(to_b).enumerate() {
        let [r, g, b] = rgb.each_ref().map(|c| floats(c, n));
        let [start, rise] = lines.each_ref().map(|c| floats(c, n));
        let grey = floats(luminance, n);
        let factor = _mm_add_ps(start, _mm_mul_ps(rise, grey));
        let y = _mm_min_ps(_mm_mul_ps(grey, factor), one);
        let (red, blue) = (_mm_sub_ps(r, g), _mm_sub_ps(b, g));
        let [r, g, b] = apart.map(|[by_red, by_blue]| {
            let apart = _mm_add_ps(_mm_mul_ps(by_red, red), _mm_mul_ps(by_blue, blue));
            _mm_mul_ps(apart, factor)
        });
        let above = _mm_max_ps(_mm_max_ps(r, g), b);
        let below = _mm_sub_ps(_mm_setzero_ps(), _mm_min_ps(_mm_min_ps(r, g), b));
        let room = _mm_sub_ps(one, y);
        let keep = _mm_min_ps(
            _mm_div_ps(room, _mm_max_ps(_mm_max_ps(above, room), least)),
            _mm_div_ps(y, _mm_max_ps(_mm_max_ps(below, y), least)),
        );
        for (to, c) in [to_r, to_g, to_b].into_iter().zip([r, g, b]) {
            let light = _mm_add_ps(y, _mm_mul_ps(keep, c));
            placed::<{ Sdr::DROP }>(light, [Sdr::FIRST, Sdr::LAST], to);
        }
    }
}
