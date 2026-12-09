//! SBR's filter banks' modulation written out in AVX2 instructions: a slot's turns, its
//! 32-point FFTs and the placing of their outputs, on eight values at a time held in
//! registers from the slot's loads to its stores.
//!
//! Every output takes the operations its twin (`crate::sbr::qmf`'s `modulate`, on
//! `pieria_vorbis::Fft`) gives it, on the same values in the same order: additions,
//! subtractions and multiplications of single floats, sign flips, and no fused
//! multiply-add, so the bits are the twin's. Only where each value sits differs.
//!
//! The FFT's input t = 8b + 4p + e (b < 4, p < 2, e < 4) is the slot's value s with t's five
//! bits reversed: s / 8 = rev2(e) and s % 8 = 4p + rev2(b), rev2 swapping two bits. With the
//! values in order, eight a register, input t sits in register rev2(e) at lane 4p + rev2(b):
//! the four registers taken in another order hold the FFT's groups of four side by side, lane
//! by lane, for its first two stages. Swapping halves between them then puts the pairs of the
//! radix-2 pass of 8 (p = 0 and 1) in registers of their own, and a 4 by 4 transpose within
//! each half gives each register a block of eight for the radix-4 pass of 32, its values in
//! the order `LANE` gives (`crate::sbr::qmf::wide`), which the outputs keep.

use std::arch::x86_64::{
    __m256, _mm_cvtss_f32, _mm_shuffle_ps, _mm256_add_ps, _mm256_castps256_ps128,
    _mm256_extractf128_ps, _mm256_mul_ps, _mm256_permute2f128_ps, _mm256_permutevar8x32_ps,
    _mm256_set1_ps, _mm256_setr_epi32, _mm256_setr_ps, _mm256_shuffle_ps, _mm256_sub_ps,
    _mm256_unpackhi_ps, _mm256_unpacklo_ps, _mm256_xor_ps,
};

use crate::sbr::qmf::{Complex, Kernel, LOW, Lanes8, PERIOD, SUBBANDS};

/// Eight complex values, real parts and imaginary parts apart.
#[derive(Clone, Copy)]
struct C8 {
    re: __m256,
    im: __m256,
}

/// Eight floats from memory, in order (the compiler loads them as one).
#[inline]
#[target_feature(enable = "avx2")]
fn load(v: &[f32; 8]) -> __m256 {
    let [a, b, c, d, e, f, g, h] = *v;
    _mm256_setr_ps(a, b, c, d, e, f, g, h)
}

/// `v`'s eight floats into memory, in order (the compiler stores them as one).
#[inline]
#[target_feature(enable = "avx2")]
fn store(v: __m256, out: &mut [f32; 8]) {
    let (low, high) = (_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v));
    *out = [
        _mm_cvtss_f32(low),
        _mm_cvtss_f32(_mm_shuffle_ps::<1>(low, low)),
        _mm_cvtss_f32(_mm_shuffle_ps::<2>(low, low)),
        _mm_cvtss_f32(_mm_shuffle_ps::<3>(low, low)),
        _mm_cvtss_f32(high),
        _mm_cvtss_f32(_mm_shuffle_ps::<1>(high, high)),
        _mm_cvtss_f32(_mm_shuffle_ps::<2>(high, high)),
        _mm_cvtss_f32(_mm_shuffle_ps::<3>(high, high)),
    ];
}

/// Eight turns' cosines and sines.
#[inline]
#[target_feature(enable = "avx2")]
fn turns(t: &Lanes8) -> C8 {
    let [c, s] = t;
    C8 {
        re: load(c),
        im: load(s),
    }
}

/// The four groups of eight of a table of 32 turns.
#[inline]
#[target_feature(enable = "avx2")]
fn turns32([c, s]: &[[f32; 32]; 2]) -> [C8; 4] {
    let (c, s) = (c.as_chunks::<8>().0, s.as_chunks::<8>().0);
    let mut out = [C8 {
        re: _mm256_set1_ps(0.0),
        im: _mm256_set1_ps(0.0),
    }; 4];
    for ((o, c), s) in out.iter_mut().zip(c).zip(s) {
        *o = C8 {
            re: load(c),
            im: load(s),
        };
    }
    out
}

#[inline]
#[target_feature(enable = "avx2")]
fn plus(a: C8, b: C8) -> C8 {
    C8 {
        re: _mm256_add_ps(a.re, b.re),
        im: _mm256_add_ps(a.im, b.im),
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn minus(a: C8, b: C8) -> C8 {
    C8 {
        re: _mm256_sub_ps(a.re, b.re),
        im: _mm256_sub_ps(a.im, b.im),
    }
}

/// `a` plus `b` times i, and `a` minus `b` times i: (a.re - b.im, a.im + b.re) and
/// (a.re + b.im, a.im - b.re).
#[inline]
#[target_feature(enable = "avx2")]
fn plus_minus_i(a: C8, b: C8) -> (C8, C8) {
    let plus = C8 {
        re: _mm256_sub_ps(a.re, b.im),
        im: _mm256_add_ps(a.im, b.re),
    };
    let minus = C8 {
        re: _mm256_add_ps(a.re, b.im),
        im: _mm256_sub_ps(a.im, b.re),
    };
    (plus, minus)
}

/// `x` turned by `w`: (x.re w.re - x.im w.im, x.re w.im + x.im w.re), the twin's order.
#[inline]
#[target_feature(enable = "avx2")]
fn rotate(x: C8, w: C8) -> C8 {
    C8 {
        re: _mm256_sub_ps(_mm256_mul_ps(x.re, w.re), _mm256_mul_ps(x.im, w.im)),
        im: _mm256_add_ps(_mm256_mul_ps(x.re, w.im), _mm256_mul_ps(x.im, w.re)),
    }
}

/// `x` with its sign flipped, as `-x` does.
#[inline]
#[target_feature(enable = "avx2")]
fn negate(x: __m256) -> __m256 {
    _mm256_xor_ps(x, _mm256_set1_ps(-0.0))
}

/// `x`'s eight lanes in reverse order.
#[inline]
#[target_feature(enable = "avx2")]
fn reverse(x: __m256) -> __m256 {
    _mm256_permutevar8x32_ps(x, _mm256_setr_epi32(7, 6, 5, 4, 3, 2, 1, 0))
}

/// The 4 by 4 transpose within each half: lane 4h + e of output c is lane 4h + c of input e.
#[inline]
#[target_feature(enable = "avx2")]
fn transpose([b0, b1, b2, b3]: [__m256; 4]) -> [__m256; 4] {
    let (t0, t1) = (_mm256_unpacklo_ps(b0, b1), _mm256_unpackhi_ps(b0, b1));
    let (t2, t3) = (_mm256_unpacklo_ps(b2, b3), _mm256_unpackhi_ps(b2, b3));
    [
        _mm256_shuffle_ps::<0x44>(t0, t2),
        _mm256_shuffle_ps::<0xee>(t0, t2),
        _mm256_shuffle_ps::<0x44>(t1, t3),
        _mm256_shuffle_ps::<0xee>(t1, t3),
    ]
}

/// One radix-2 butterfly on eight pairs: `b` turned by `w`, added to `a` and taken from it.
#[inline]
#[target_feature(enable = "avx2")]
fn butterfly(a: C8, b: C8, w: C8) -> (C8, C8) {
    let t = rotate(b, w);
    (plus(a, t), minus(a, t))
}

/// `pieria_vorbis::Fft::run` of 32 points on the values `x` in order (the FFT's input
/// bit-reversed): its two first stages, its radix-2 pass of 8, its radix-4 pass of 32. The
/// output in order by register, each register's eight in `LANE`'s order.
#[inline]
#[target_feature(enable = "avx2")]
fn fft(x: [C8; 4], k: &Kernel) -> [C8; 4] {
    // Group element e sits in register rev2(e), at lane 4p + c, c = rev2(b).
    let [x0, x2, x1, x3] = x;
    let (a0, a1, a2, a3) = (plus(x0, x1), minus(x0, x1), plus(x2, x3), minus(x2, x3));
    let (b1, b3) = plus_minus_i(a1, a3);
    let (b0, b2) = (plus(a0, a2), minus(a0, a2));
    // Register (p, e1) takes half p of element 2 e1 + e0 into its half e0.
    let halves = |low: C8, high: C8| {
        let first = C8 {
            re: _mm256_permute2f128_ps::<0x20>(low.re, high.re),
            im: _mm256_permute2f128_ps::<0x20>(low.im, high.im),
        };
        let second = C8 {
            re: _mm256_permute2f128_ps::<0x31>(low.re, high.re),
            im: _mm256_permute2f128_ps::<0x31>(low.im, high.im),
        };
        (first, second)
    };
    let (s00, s10) = halves(b0, b1);
    let (s01, s11) = halves(b2, b3);
    let [w0, w1] = &k.w8;
    let (s00, s10) = butterfly(s00, s10, turns(w0));
    let (s01, s11) = butterfly(s01, s11, turns(w1));
    // Rows 2p + e1: register c then holds block rev2(c), lane 4 e0 + 2p + e1 its value
    // 4p + 2 e1 + e0.
    let rows = [s00, s01, s10, s11];
    let [r0, r1, r2, r3] = transpose(rows.map(|v| v.re));
    let [i0, i1, i2, i3] = transpose(rows.map(|v| v.im));
    let (q0, q2) = (C8 { re: r0, im: i0 }, C8 { re: r1, im: i1 });
    let (q1, q3) = (C8 { re: r2, im: i2 }, C8 { re: r3, im: i3 });
    let (w1, w2) = (turns(&k.w1), turns(&k.w2));
    let (t1, t3) = (rotate(q1, w2), rotate(q3, w2));
    let (a0, a1, a2, a3) = (plus(q0, t1), minus(q0, t1), plus(q2, t3), minus(q2, t3));
    let (u2, u3) = (rotate(a2, w1), rotate(a3, w1));
    let (o1, o3) = plus_minus_i(a1, u3);
    [plus(a0, u2), o1, minus(a0, u2), o3]
}

/// Four streams of eight in `LANE`'s order, `a`, `b`, `c` and `d`, interleaved by value:
/// a0 b0 c0 d0 a1 b1 ... Lanes l and 4 + l hold values 2l and 2l + 1, so each register of
/// the result takes the two lanes the 4 by 4 transpose within halves puts in it.
#[inline]
#[target_feature(enable = "avx2")]
fn interleave4([a, b, c, d]: [__m256; 4]) -> [__m256; 4] {
    let (u0, u1) = (_mm256_unpacklo_ps(a, b), _mm256_unpackhi_ps(a, b));
    let (v0, v1) = (_mm256_unpacklo_ps(c, d), _mm256_unpackhi_ps(c, d));
    [
        _mm256_shuffle_ps::<0x44>(u0, v0),
        _mm256_shuffle_ps::<0xee>(u0, v0),
        _mm256_shuffle_ps::<0x44>(u1, v1),
        _mm256_shuffle_ps::<0xee>(u1, v1),
    ]
}

/// Two streams of eight in order interleaved: a0 b0 a1 b1 ...
#[inline]
#[target_feature(enable = "avx2")]
fn interleave2(a: __m256, b: __m256) -> [__m256; 2] {
    let (low, high) = (_mm256_unpacklo_ps(a, b), _mm256_unpackhi_ps(a, b));
    [
        _mm256_permute2f128_ps::<0x20>(low, high),
        _mm256_permute2f128_ps::<0x31>(low, high),
    ]
}

/// The analysis bank's slot from its 64 folded sums, as `Analysis::modulate`.
#[target_feature(enable = "avx2")]
pub(super) fn analysis(folded: &[f32; 64], k: &Kernel) -> [Complex; LOW] {
    let (u, _) = folded.as_chunks::<8>();
    let pre = turns32(&k.pre);
    let mut x = pre;
    for ((x, w), (low, high)) in x.iter_mut().zip(pre).zip(u.iter().zip(u.iter().skip(4))) {
        *x = rotate(
            C8 {
                re: load(low),
                im: load(high),
            },
            w,
        );
    }
    let [y0, y1, y2, y3] = fft(x, k);
    // The second half's outputs are turned conjugated.
    let conjugate = |y: C8| C8 {
        re: y.re,
        im: negate(y.im),
    };
    let [p0, p1, p2, p3] = turns32(&k.post);
    let (y0, y1) = (rotate(y0, p0), rotate(y1, p1));
    let (y2, y3) = (rotate(conjugate(y2), p2), rotate(conjugate(y3), p3));
    // Subband 2c is output c, subband 2c + 1 output 31 - c: in `LANE`'s order, output 31 - c
    // of the last block sits in the lane opposite c's of the first.
    let first = interleave4([y0.re, y0.im, reverse(y3.re), reverse(y3.im)]);
    let second = interleave4([y1.re, y1.im, reverse(y2.re), reverse(y2.im)]);
    let mut floats = [[0.0f32; 8]; 8];
    for (to, v) in floats.iter_mut().zip(first.into_iter().chain(second)) {
        store(v, to);
    }
    let mut slot = [Complex::default(); LOW];
    for (to, &[re, im]) in slot
        .iter_mut()
        .zip(floats.as_flattened().as_chunks::<2>().0)
    {
        *to = Complex { re, im };
    }
    slot
}

/// Two pairs of complex values, four floats each, as the two halves of a register.
#[inline]
#[target_feature(enable = "avx2")]
fn load_pairs([a, b]: &[Complex; 2], [c, d]: &[Complex; 2]) -> __m256 {
    _mm256_setr_ps(a.re, a.im, b.re, b.im, c.re, c.im, d.re, d.im)
}

/// A synthesis slot's modulated sums `v` from its 64 subbands, as the twin's `modulate`.
#[target_feature(enable = "avx2")]
pub(super) fn synthesis(slot: &[Complex; SUBBANDS], k: &Kernel, v: &mut [f32; PERIOD]) {
    // Subbands 2j and 2j + 1, four floats, the first the low subband of pair j, the second
    // the high one of pair 31 - j. Each block of eight pairs loads as four registers, pairs
    // m and 4 + m in register m's halves; the transpose within halves gives the low
    // subbands' real parts, their imaginary parts, then the high ones', for pairs in order.
    let backwards = _mm256_setr_epi32(7, 6, 5, 4, 3, 2, 1, 0);
    let zero = _mm256_set1_ps(0.0);
    let (pairs, _) = slot.as_chunks::<2>();
    let (blocks, _) = pairs.as_chunks::<8>();
    let rows: [[__m256; 4]; 4] = std::array::from_fn(|b| {
        blocks.get(b).map_or([zero; 4], |block| {
            let [a0, a1, a2, a3, b0, b1, b2, b3] = block;
            transpose([
                load_pairs(a0, b0),
                load_pairs(a1, b1),
                load_pairs(a2, b2),
                load_pairs(a3, b3),
            ])
        })
    });
    let pre = turns32(&k.pre);
    let inputs = |b: usize| {
        let [l_re, l_im, _, _] = rows.get(b).copied().unwrap_or([zero; 4]);
        let [_, _, h_re, h_im] = rows.get(3 - b).copied().unwrap_or([zero; 4]);
        let (h_re, h_im) = (
            _mm256_permutevar8x32_ps(h_re, backwards),
            _mm256_permutevar8x32_ps(h_im, backwards),
        );
        let w = pre.get(b).copied().unwrap_or(C8 { re: zero, im: zero });
        let sum = C8 {
            re: _mm256_add_ps(l_re, h_im),
            im: negate(_mm256_add_ps(h_re, l_im)),
        };
        let difference = C8 {
            re: _mm256_sub_ps(l_re, h_im),
            im: _mm256_sub_ps(l_im, h_re),
        };
        (rotate(sum, w), rotate(difference, w))
    };
    let sums: [C8; 4] = std::array::from_fn(|b| inputs(b).0);
    let differences: [C8; 4] = std::array::from_fn(|b| inputs(b).1);
    let post = turns32(&k.post);
    let (mut p, mut q) = (fft(sums, k), fft(differences, k));
    for ((p, q), w) in p.iter_mut().zip(&mut q).zip(post) {
        (*p, *q) = (rotate(*p, w), rotate(*q, w));
    }
    // v(2k) and v(64 + 2k) from q's output k, v(2k + 1) and v(65 + 2k) from p's output
    // 31 - k, each put in order from `LANE`'s.
    let in_order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
    let reversed = _mm256_setr_epi32(7, 3, 6, 2, 5, 1, 4, 0);
    let (out, _) = v.as_chunks_mut::<8>();
    let (low, high) = out.split_at_mut(8);
    let blocks = low
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(high.as_chunks_mut::<2>().0);
    for (([l0, l1], [h0, h1]), (q, p)) in blocks.zip(q.iter().zip(p.iter().rev())) {
        let (q_re, q_im) = (
            _mm256_permutevar8x32_ps(q.re, in_order),
            _mm256_permutevar8x32_ps(q.im, in_order),
        );
        let (p_re, p_im) = (
            _mm256_permutevar8x32_ps(p.re, reversed),
            _mm256_permutevar8x32_ps(p.im, reversed),
        );
        let [a, b] = interleave2(q_re, p_im);
        store(a, l0);
        store(b, l1);
        let [a, b] = interleave2(negate(q_im), negate(p_re));
        store(a, h0);
        store(b, h1);
    }
}
