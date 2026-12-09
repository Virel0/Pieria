//! Parametric stereo's mixing of one slot written out in AVX2 instructions: eight lanes'
//! mixes moved along their envelope, and both channels mixed from the lanes' mono and
//! decorrelated values, in registers from the loads to the stores.
//!
//! Every output takes the operations its twin (`crate::ps::mix`'s `Lanes::mix`) gives it, on
//! the same values in the same order: additions, subtractions and multiplications of single
//! floats, and no fused multiply-add, so the bits are the twin's.

use std::arch::x86_64::{
    __m256, _mm_cvtss_f32, _mm_shuffle_ps, _mm256_add_ps, _mm256_castpd_ps, _mm256_castps_pd,
    _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_mul_ps, _mm256_permute2f128_ps,
    _mm256_permute4x64_pd, _mm256_set1_ps, _mm256_setr_ps, _mm256_shuffle_ps, _mm256_sub_ps,
    _mm256_unpackhi_ps, _mm256_unpacklo_ps,
};

use crate::sbr::qmf::Complex;

/// Eight floats from memory, in order (the compiler loads them as one).
#[inline]
#[target_feature(enable = "avx2")]
fn load(v: &[f32; 8]) -> __m256 {
    let [a, b, c, d, e, f, g, h] = *v;
    _mm256_setr_ps(a, b, c, d, e, f, g, h)
}

/// Eight complex values' real parts and imaginary parts, in order.
#[inline]
#[target_feature(enable = "avx2")]
fn load_complex(v: &[Complex; 8]) -> (__m256, __m256) {
    let [a, b, c, d, e, f, g, h] = *v;
    let low = _mm256_setr_ps(a.re, a.im, b.re, b.im, c.re, c.im, d.re, d.im);
    let high = _mm256_setr_ps(e.re, e.im, f.re, f.im, g.re, g.im, h.re, h.im);
    // Lanes 0 1 4 5 2 3 6 7, put in order by moving pairs.
    let re = _mm256_shuffle_ps::<0x88>(low, high);
    let im = _mm256_shuffle_ps::<0xdd>(low, high);
    let in_order = |x: __m256| _mm256_castpd_ps(_mm256_permute4x64_pd::<0xd8>(_mm256_castps_pd(x)));
    (in_order(re), in_order(im))
}

/// `v`'s eight floats, in order.
#[inline]
#[target_feature(enable = "avx2")]
fn floats(v: __m256) -> [f32; 8] {
    let (low, high) = (_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v));
    [
        _mm_cvtss_f32(low),
        _mm_cvtss_f32(_mm_shuffle_ps::<1>(low, low)),
        _mm_cvtss_f32(_mm_shuffle_ps::<2>(low, low)),
        _mm_cvtss_f32(_mm_shuffle_ps::<3>(low, low)),
        _mm_cvtss_f32(high),
        _mm_cvtss_f32(_mm_shuffle_ps::<1>(high, high)),
        _mm_cvtss_f32(_mm_shuffle_ps::<2>(high, high)),
        _mm_cvtss_f32(_mm_shuffle_ps::<3>(high, high)),
    ]
}

/// Eight complex values from their real parts and imaginary parts, into memory.
#[inline]
#[target_feature(enable = "avx2")]
fn store_complex(re: __m256, im: __m256, out: &mut [Complex; 8]) {
    let (low, high) = (_mm256_unpacklo_ps(re, im), _mm256_unpackhi_ps(re, im));
    let first = floats(_mm256_permute2f128_ps::<0x20>(low, high));
    let second = floats(_mm256_permute2f128_ps::<0x31>(low, high));
    let pairs = first
        .as_chunks::<2>()
        .0
        .iter()
        .chain(second.as_chunks::<2>().0);
    for (o, &[re, im]) in out.iter_mut().zip(pairs) {
        *o = Complex { re, im };
    }
}

/// `Lanes::mix` of `N` lanes, a multiple of eight: each lane's eight mix values `from` plus
/// `span` times `t`, then each channel's real and imaginary part, (m_re x_re - m_im x_im) +
/// (d_re y_re - d_im y_im) and (m_re x_im + m_im x_re) + (d_re y_im + d_im y_re), m and d
/// the channel's shares of `x`, the mono signal, and of `y`, the decorrelated one.
#[target_feature(enable = "avx2")]
pub(super) fn mix<const N: usize>(
    from: &[[f32; N]; 8],
    span: &[[f32; N]; 8],
    t: f32,
    (x, y): (&[Complex; N], &[Complex; N]),
    [left, right]: [&mut [Complex; N]; 2],
) {
    let t = _mm256_set1_ps(t);
    let (from, span) = (
        from.each_ref().map(|lane| lane.as_chunks::<8>().0),
        span.each_ref().map(|lane| lane.as_chunks::<8>().0),
    );
    let signals = x.as_chunks::<8>().0.iter().zip(y.as_chunks::<8>().0);
    let outputs = left.as_chunks_mut::<8>().0.iter_mut();
    let outputs = outputs.zip(right.as_chunks_mut::<8>().0.iter_mut());
    for (g, ((x, y), (l, r))) in signals.zip(outputs).enumerate() {
        let mut m = [_mm256_set1_ps(0.0); 8];
        for ((m, f), s) in m.iter_mut().zip(&from).zip(&span) {
            if let (Some(f), Some(s)) = (f.get(g), s.get(g)) {
                *m = _mm256_add_ps(load(f), _mm256_mul_ps(load(s), t));
            }
        }
        let (xr, xi) = load_complex(x);
        let (yr, yi) = load_complex(y);
        let [l0, l1, l2, l3, r0, r1, r2, r3] = m;
        for (out, [mr, mi, dr, di]) in [(l, [l0, l1, l2, l3]), (r, [r0, r1, r2, r3])] {
            let re = _mm256_add_ps(
                _mm256_sub_ps(_mm256_mul_ps(mr, xr), _mm256_mul_ps(mi, xi)),
                _mm256_sub_ps(_mm256_mul_ps(dr, yr), _mm256_mul_ps(di, yi)),
            );
            let im = _mm256_add_ps(
                _mm256_add_ps(_mm256_mul_ps(mr, xi), _mm256_mul_ps(mi, xr)),
                _mm256_add_ps(_mm256_mul_ps(dr, yi), _mm256_mul_ps(di, yr)),
            );
            store_complex(re, im, out);
        }
    }
}
