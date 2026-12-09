//! The 512-point inverse transform up to its windowing (ETSI TS 102 366, 6.9.4.1) written out
//! in AVX2 instructions: the multiplication before the FFT, the 128-point FFT and the
//! multiplication after it, eight values to a register.
//!
//! Every value takes the operations its twin (`Imdct::long_one` and `crate::fft::Fft`) gives
//! it, on the same values in the same order: additions, subtractions and multiplications of
//! single floats, and no fused multiply-add, so the bits are the twin's. Only where each
//! value sits differs, as `crate::imdct::wide` lays out: the FFT's input k = 8m + l, made in
//! order, sits in register m at lane l, which puts the four values of each of the FFT's first
//! two stages' butterflies in four registers at one lane; an 8 by 8 transpose then does the
//! same for its last two stages; a permutation within registers puts its outputs in order.

use std::arch::x86_64::{
    __m256, _mm_cvtss_f32, _mm_shuffle_ps, _mm256_add_ps, _mm256_castpd_ps, _mm256_castps_pd,
    _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_mul_ps, _mm256_permute2f128_ps,
    _mm256_permute4x64_pd, _mm256_permutevar8x32_ps, _mm256_set1_ps, _mm256_setr_epi32,
    _mm256_setr_ps, _mm256_shuffle_ps, _mm256_sub_ps, _mm256_unpackhi_ps, _mm256_unpacklo_ps,
};

use crate::imdct::{BLOCK, Lane, Long};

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

/// `x` times `(c, s)` as the FFT's stages multiply: (x.re c - x.im s, x.re s + x.im c).
#[inline]
#[target_feature(enable = "avx2")]
fn turn(x: C8, c: __m256, s: __m256) -> C8 {
    C8 {
        re: _mm256_sub_ps(_mm256_mul_ps(x.re, c), _mm256_mul_ps(x.im, s)),
        im: _mm256_add_ps(_mm256_mul_ps(x.re, s), _mm256_mul_ps(x.im, c)),
    }
}

/// Twiddles W^j, W^2j and W^3j, each a real part and an imaginary part.
type Turns3 = [__m256; 6];

/// One radix-4 butterfly as `crate::fft`'s `radix4` on `q`, the quarters in order, with
/// twiddles `w`: a1 from the third quarter, a2 from the second.
#[inline]
#[target_feature(enable = "avx2")]
fn radix4(q: [C8; 4], w: Turns3) -> [C8; 4] {
    let [q0, q1, q2, q3] = q;
    let [r1, i1, r2, i2, r3, i3] = w;
    let (a0, a1, a2, a3) = (q0, turn(q2, r1, i1), turn(q1, r2, i2), turn(q3, r3, i3));
    let (t0, t1, t2, t3) = (plus(a0, a2), minus(a0, a2), plus(a1, a3), minus(a1, a3));
    let o1 = C8 {
        re: _mm256_sub_ps(t1.re, t3.im),
        im: _mm256_add_ps(t1.im, t3.re),
    };
    let o3 = C8 {
        re: _mm256_add_ps(t1.re, t3.im),
        im: _mm256_sub_ps(t1.im, t3.re),
    };
    [plus(t0, t2), o1, minus(t0, t2), o3]
}

/// `crate::fft`'s first radix-4 stage on four registers' lanes, the four points in order.
#[inline]
#[target_feature(enable = "avx2")]
fn first_radix4([r0, r1, r2, r3]: [C8; 4]) -> [C8; 4] {
    let (t0, t1, t2, t3) = (plus(r0, r1), minus(r0, r1), plus(r2, r3), minus(r2, r3));
    let o1 = C8 {
        re: _mm256_sub_ps(t1.re, t3.im),
        im: _mm256_add_ps(t1.im, t3.re),
    };
    let o3 = C8 {
        re: _mm256_add_ps(t1.re, t3.im),
        im: _mm256_sub_ps(t1.im, t3.re),
    };
    [plus(t0, t2), o1, minus(t0, t2), o3]
}

/// The 8 by 8 transpose: lane ρ of output c is lane c of input ρ.
#[inline]
#[target_feature(enable = "avx2")]
fn transpose(r: [__m256; 8]) -> [__m256; 8] {
    let [r0, r1, r2, r3, r4, r5, r6, r7] = r;
    let (t0, t1) = (_mm256_unpacklo_ps(r0, r1), _mm256_unpackhi_ps(r0, r1));
    let (t2, t3) = (_mm256_unpacklo_ps(r2, r3), _mm256_unpackhi_ps(r2, r3));
    let (t4, t5) = (_mm256_unpacklo_ps(r4, r5), _mm256_unpackhi_ps(r4, r5));
    let (t6, t7) = (_mm256_unpacklo_ps(r6, r7), _mm256_unpackhi_ps(r6, r7));
    let (s0, s1) = (
        _mm256_shuffle_ps::<0x44>(t0, t2),
        _mm256_shuffle_ps::<0xee>(t0, t2),
    );
    let (s2, s3) = (
        _mm256_shuffle_ps::<0x44>(t1, t3),
        _mm256_shuffle_ps::<0xee>(t1, t3),
    );
    let (s4, s5) = (
        _mm256_shuffle_ps::<0x44>(t4, t6),
        _mm256_shuffle_ps::<0xee>(t4, t6),
    );
    let (s6, s7) = (
        _mm256_shuffle_ps::<0x44>(t5, t7),
        _mm256_shuffle_ps::<0xee>(t5, t7),
    );
    [
        _mm256_permute2f128_ps::<0x20>(s0, s4),
        _mm256_permute2f128_ps::<0x20>(s1, s5),
        _mm256_permute2f128_ps::<0x20>(s2, s6),
        _mm256_permute2f128_ps::<0x20>(s3, s7),
        _mm256_permute2f128_ps::<0x31>(s0, s4),
        _mm256_permute2f128_ps::<0x31>(s1, s5),
        _mm256_permute2f128_ps::<0x31>(s2, s6),
        _mm256_permute2f128_ps::<0x31>(s3, s7),
    ]
}

/// The FFT's input in order: the coefficients' multiplication before it, of `x`'s 256.
#[inline]
#[target_feature(enable = "avx2")]
fn inputs(x: &[f32; BLOCK], k: &Long) -> [C8; 16] {
    // Z[k] = (X[255 − 2k] + i·X[2k])·(c + i·s). Each 16 coefficients split into their eight
    // even ones and eight odd ones, in lanes 0 1 4 5 2 3 6 7; the odd ones for k come from the
    // 16 at 255 − 2k, backwards.
    let backwards = _mm256_setr_epi32(7, 6, 3, 2, 5, 4, 1, 0);
    let zero = _mm256_set1_ps(0.0);
    let (chunks, _) = x.as_chunks::<8>().0.as_chunks::<2>();
    let halves = |m: usize| {
        chunks
            .get(m)
            .map_or((zero, zero), |[a, b]| (load(a), load(b)))
    };
    let [c, s] = &k.turns;
    let (c, s) = (c.as_chunks::<8>().0, s.as_chunks::<8>().0);
    let turns = |m: usize| match (c.get(m), s.get(m)) {
        (Some(c), Some(s)) => (load(c), load(s)),
        _ => (zero, zero),
    };
    std::array::from_fn(|m| {
        let (a, b) = halves(m);
        let pairs = _mm256_castps_pd(_mm256_shuffle_ps::<0x88>(a, b));
        let e = _mm256_castpd_ps(_mm256_permute4x64_pd::<0xd8>(pairs));
        let (a, b) = halves(15 - m);
        let o = _mm256_permutevar8x32_ps(_mm256_shuffle_ps::<0xdd>(a, b), backwards);
        let (c, s) = turns(m);
        C8 {
            re: _mm256_sub_ps(_mm256_mul_ps(o, c), _mm256_mul_ps(e, s)),
            im: _mm256_add_ps(_mm256_mul_ps(e, c), _mm256_mul_ps(o, s)),
        }
    })
}

/// [`transpose`] of eight complex registers' real parts and imaginary parts.
#[inline]
#[target_feature(enable = "avx2")]
fn transpose_complex(rows: [C8; 8]) -> [C8; 8] {
    let (re, im) = (transpose(rows.map(|v| v.re)), transpose(rows.map(|v| v.im)));
    let [r0, r1, r2, r3, r4, r5, r6, r7] = re;
    let [i0, i1, i2, i3, i4, i5, i6, i7] = im;
    let c = |re, im| C8 { re, im };
    [
        c(r0, i0),
        c(r1, i1),
        c(r2, i2),
        c(r3, i3),
        c(r4, i4),
        c(r5, i5),
        c(r6, i6),
        c(r7, i7),
    ]
}

/// The radix-2 stage on a pair: `b` turned by `(c, s)`, added to `a` and taken from it.
#[inline]
#[target_feature(enable = "avx2")]
fn radix2(a: C8, b: C8, [c, s]: &[Lane; 2]) -> (C8, C8) {
    let (c, s) = (load(c), load(s));
    let br = _mm256_sub_ps(_mm256_mul_ps(b.re, c), _mm256_mul_ps(b.im, s));
    let bi = _mm256_add_ps(_mm256_mul_ps(b.re, s), _mm256_mul_ps(b.im, c));
    let sum = C8 {
        re: _mm256_add_ps(a.re, br),
        im: _mm256_add_ps(a.im, bi),
    };
    let difference = C8 {
        re: _mm256_sub_ps(a.re, br),
        im: _mm256_sub_ps(a.im, bi),
    };
    (sum, difference)
}

/// Twiddles of one stage from their values, each the same in every lane.
#[inline]
#[target_feature(enable = "avx2")]
fn broadcast(w: &[f32; 6]) -> Turns3 {
    let [r1, i1, r2, i2, r3, i3] = *w;
    [r1, i1, r2, i2, r3, i3].map(|v| _mm256_set1_ps(v))
}

/// Twiddles of one stage, lane by lane.
#[inline]
#[target_feature(enable = "avx2")]
fn by_lane(w: &[Lane; 6]) -> Turns3 {
    let [r1, i1, r2, i2, r3, i3] = w;
    [load(r1), load(i1), load(r2), load(i2), load(r3), load(i3)]
}

/// `Imdct::long_one`: the 512-point transform of `x` up to its windowing, leaving `y` in `re`
/// and `im`, in order.
#[target_feature(enable = "avx2")]
pub(super) fn long(x: &[f32; BLOCK], k: &Long, re: &mut [f32; 128], im: &mut [f32; 128]) {
    // FFT position p sits in register 8 p0 + 4 p1 + 2 p2 + p3. The first stage takes the
    // positions 4g to 4g + 3, in registers c, 8 + c, 4 + c and 12 + c.
    let [
        n0,
        n1,
        n2,
        n3,
        n4,
        n5,
        n6,
        n7,
        n8,
        n9,
        n10,
        n11,
        n12,
        n13,
        n14,
        n15,
    ] = inputs(x, k);
    let [n0, n8, n4, n12] = first_radix4([n0, n8, n4, n12]);
    let [n1, n9, n5, n13] = first_radix4([n1, n9, n5, n13]);
    let [n2, n10, n6, n14] = first_radix4([n2, n10, n6, n14]);
    let [n3, n11, n7, n15] = first_radix4([n3, n11, n7, n15]);
    // The stage of 4: for each j, the quarters 16G + 4q + j, q = 2 p3 + p2.
    let [w0, w1, w2, w3] = &k.four;
    let [n0, n2, n1, n3] = radix4([n0, n2, n1, n3], broadcast(w0));
    let [n8, n10, n9, n11] = radix4([n8, n10, n9, n11], broadcast(w1));
    let [n4, n6, n5, n7] = radix4([n4, n6, n5, n7], broadcast(w2));
    let [n12, n14, n13, n15] = radix4([n12, n14, n13, n15], broadcast(w3));
    // Registers 2ρ + p3, ρ = 4 p0 + 2 p1 + p2, transposed: register (p3, λ) at lane ρ,
    // λ = 4 p4 + 2 p5 + p6.
    let [a0, a1, a2, a3, a4, a5, a6, a7] = transpose_complex([n0, n2, n4, n6, n8, n10, n12, n14]);
    let [b0, b1, b2, b3, b4, b5, b6, b7] = transpose_complex([n1, n3, n5, n7, n9, n11, n13, n15]);
    // The stage of 16: quarters q = 2 p5 + p4 at λ = p6, 4 + p6, 2 + p6 and 6 + p6.
    let [s0, s1] = &k.sixteen;
    let (s0, s1) = (by_lane(s0), by_lane(s1));
    let [a0, a4, a2, a6] = radix4([a0, a4, a2, a6], s0);
    let [a1, a5, a3, a7] = radix4([a1, a5, a3, a7], s0);
    let [b0, b4, b2, b6] = radix4([b0, b4, b2, b6], s1);
    let [b1, b5, b3, b7] = radix4([b1, b5, b3, b7], s1);
    // The radix-2 stage: p6 = 0 and 1, at λ and λ + 1.
    let [[l0, l1, l2, l3], [m0, m1, m2, m3]] = &k.last;
    let ((a0, a1), (a2, a3)) = (radix2(a0, a1, l0), radix2(a2, a3, l1));
    let ((a4, a5), (a6, a7)) = (radix2(a4, a5, l2), radix2(a6, a7, l3));
    let ((b0, b1), (b2, b3)) = (radix2(b0, b1, m0), radix2(b2, b3, m1));
    let ((b4, b5), (b6, b7)) = (radix2(b4, b5, m2), radix2(b6, b7, m3));
    // Outputs 8 (4 p6 + 2 p5 + p4) + p3 to 8 more are in register (p3, λ), their order the
    // lanes' bits reversed. Then the multiplication after the FFT, (r·c − i·s, i·c + r·s).
    let blocks = [
        a0, b0, a4, b4, a2, b2, a6, b6, a1, b1, a5, b5, a3, b3, a7, b7,
    ];
    let in_order = _mm256_setr_epi32(0, 4, 2, 6, 1, 5, 3, 7);
    let [c, s] = &k.turns;
    let turns = c.as_chunks::<8>().0.iter().zip(s.as_chunks::<8>().0);
    let outputs = re
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(im.as_chunks_mut::<8>().0);
    for ((y, (c, s)), (re, im)) in blocks.iter().zip(turns).zip(outputs) {
        let (r, i) = (
            _mm256_permutevar8x32_ps(y.re, in_order),
            _mm256_permutevar8x32_ps(y.im, in_order),
        );
        let (c, s) = (load(c), load(s));
        store(_mm256_sub_ps(_mm256_mul_ps(r, c), _mm256_mul_ps(i, s)), re);
        store(_mm256_add_ps(_mm256_mul_ps(i, c), _mm256_mul_ps(r, s)), im);
    }
}
