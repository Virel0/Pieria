//! Levels four at a time (`crate::simd::quant`).

use std::arch::x86_64::{
    __m128, __m128d, __m128i, _mm_add_ps, _mm_and_ps, _mm_andnot_ps, _mm_andnot_si128,
    _mm_castps_si128, _mm_castsi128_ps, _mm_cmpeq_epi32, _mm_cmpge_ps, _mm_cmpgt_ps, _mm_cmplt_ps,
    _mm_cmpnlt_ps, _mm_cvtepi32_ps, _mm_cvtpd_ps, _mm_cvttps_epi32, _mm_loadu_pd, _mm_min_epi32,
    _mm_movelh_ps, _mm_movemask_ps, _mm_mul_ps, _mm_or_ps, _mm_or_si128, _mm_set1_epi32,
    _mm_set1_ps, _mm_setzero_si128, _mm_sign_epi32, _mm_storeu_si128, _mm_sub_ps,
};

use crate::simd::quant::Rule;

/// The most steps a coefficient may have for the guess to be trusted. The conversion to
/// `f32`, the reciprocal's and the multiplication's roundings put it off by at most
/// 3 · 2^-24 of itself, under 2^-12 here, and the addition by 2^-14 more: well within
/// [`DOUBT`].
const SURE: f32 = 1024.0;
/// How near a whole number the guess's steps may come and still tell the level.
const DOUBT: f32 = 1.0 / 1024.0;
/// How near, as a share of it, the magnitude a level of ±1 is kept from a coefficient may
/// come and still tell which side it is on: `f32` is within 2^-23 of either, and the rule's
/// own `f64` sums far nearer.
const NEAR: f32 = 1.0 / 65_536.0;

/// [`crate::simd::quant::levels`] with SSE4.1.
pub(in crate::simd) fn levels_sse41(coefficients: &[f64], rule: &Rule, levels: &mut [i32]) {
    checked!(levels_inner(coefficients, rule, levels));
}

/// Two coefficients as a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_two(v: &[f64; 2]) -> __m128d {
    // SAFETY: the array holds the 2 values read.
    unsafe { _mm_loadu_pd(v.as_ptr()) }
}

/// Four levels into `out`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_four(out: &mut [i32; 4], v: __m128i) {
    // SAFETY: the array holds the 4 values written.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast::<__m128i>(), v) };
}

/// Four coefficients in `f32`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn four(v: &[f64; 4]) -> __m128 {
    let [a, b, c, d] = *v;
    _mm_movelh_ps(
        _mm_cvtpd_ps(load_two(&[a, b])),
        _mm_cvtpd_ps(load_two(&[c, d])),
    )
}

/// [`crate::simd::quant::levels`] four at a time.
#[target_feature(enable = "sse4.1")]
fn levels_inner(coefficients: &[f64], rule: &Rule, levels: &mut [i32]) {
    let n = coefficients.len().min(levels.len());
    let (Some(coefficients), Some(levels)) = (coefficients.get(..n), levels.get_mut(..n)) else {
        return;
    };
    let kept_from = rule.kept_from() as f32;
    // Under this every level is 0: too small to round to 1, or dropped at 1 and too small
    // to round to 2.
    let least = ((1.0 - rule.round) * rule.step) as f32;
    let nothing = least.max(kept_from.min((least as f64 + rule.step) as f32)) * (1.0 - NEAR);
    let nothing = _mm_set1_ps(nothing);
    let (low, high) = (kept_from * (1.0 - NEAR), kept_from * (1.0 + NEAR));
    let (low, high) = (_mm_set1_ps(low), _mm_set1_ps(high));
    let (inverse, round) = (
        _mm_set1_ps((1.0 / rule.step) as f32),
        _mm_set1_ps(rule.round as f32),
    );
    let (sure, doubt) = (_mm_set1_ps(SURE), _mm_set1_ps(DOUBT));
    let clear = _mm_set1_ps(1.0 - DOUBT);
    let (one, most) = (_mm_set1_epi32(1), _mm_set1_epi32(rule.most));
    let sign = _mm_set1_ps(-0.0);
    let (parts, rest) = coefficients.as_chunks::<4>();
    let (outs, last) = levels.as_chunks_mut::<4>();
    for (part, out) in parts.iter().zip(outs) {
        let x = four(part);
        let size = _mm_andnot_ps(sign, x);
        if _mm_movemask_ps(_mm_cmplt_ps(size, nothing)) == 15 {
            store_four(out, _mm_setzero_si128());
            continue;
        }
        let steps = _mm_add_ps(_mm_mul_ps(size, inverse), round);
        let whole = _mm_cvttps_epi32(steps);
        let part_of = _mm_sub_ps(steps, _mm_cvtepi32_ps(whole));
        // Lanes too near a whole number, or not under what is sure.
        let edges = _mm_or_ps(_mm_cmplt_ps(part_of, doubt), _mm_cmpgt_ps(part_of, clear));
        let unsure = _mm_or_ps(edges, _mm_cmpnlt_ps(steps, sure));
        let level = _mm_min_epi32(whole, most);
        let ones = _mm_cmpeq_epi32(level, one);
        // Of the lanes at 1, those that are dropped and those too near the edge to tell.
        let small = _mm_and_ps(_mm_castsi128_ps(ones), _mm_cmplt_ps(size, high));
        let near = _mm_and_ps(small, _mm_cmpge_ps(size, low));
        if _mm_movemask_ps(_mm_or_ps(unsure, near)) != 0 {
            for (level, &x) in out.iter_mut().zip(part) {
                *level = rule.level(x);
            }
            continue;
        }
        let level = _mm_andnot_si128(_mm_castps_si128(small), level);
        // The sign bit of each coefficient, over a one for the sign function to read.
        let signs = _mm_or_si128(_mm_castps_si128(x), one);
        store_four(out, _mm_sign_epi32(level, signs));
    }
    for (level, &x) in last.iter_mut().zip(rest) {
        *level = rule.level(x);
    }
}
