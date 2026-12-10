//! The inverse DCT added to its prediction (`crate::simd::idct_add`) with SSE4.1.
//!
//! Each sum takes its twin's single-precision operations in its twin's order. The integers
//! are then packed to 16 bits with saturation and added to the prediction with saturation,
//! where the twin saturates them to [-256, 255] first: a sum outside that range saturates the
//! sample to 0 or 255 either way, as the prediction is 0 to 255.

use std::arch::x86_64::{
    __m128, __m128i, _MM_FROUND_NO_EXC, _MM_FROUND_TO_NEAREST_INT, _mm_add_ps, _mm_adds_epi16,
    _mm_and_ps, _mm_castps_si128, _mm_castsi128_ps, _mm_cmpge_ps, _mm_cvtepi32_ps,
    _mm_cvtepu8_epi16, _mm_cvtps_epi32, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_max_ps,
    _mm_movemask_ps, _mm_mul_ps, _mm_packs_epi32, _mm_packus_epi16, _mm_round_ps, _mm_set1_epi16,
    _mm_set1_epi32, _mm_set1_ps, _mm_setr_epi32, _mm_setr_ps, _mm_setzero_ps, _mm_shuffle_ps,
    _mm_sub_epi32, _mm_sub_ps,
};

use crate::block::Block;
use crate::idct::{self, BASIS, CORNER, K};
use crate::simd::{Dest, Way, way};

/// Four floats from the start of `v`, in order (the compiler loads them as one).
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(v: &[f32; 8], half: usize) -> __m128 {
    let (low, high) = v.split_at(4);
    let q = if half == 0 { low } else { high };
    let mut it = q.iter().copied();
    let mut next = || it.next().unwrap_or(0.0);
    _mm_setr_ps(next(), next(), next(), next())
}

/// Lane `L` of `v` in every lane.
#[inline]
#[target_feature(enable = "sse4.1")]
fn lane<const L: i32>(v: __m128) -> __m128 {
    _mm_shuffle_ps::<L>(v, v)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn add(a: __m128, b: __m128) -> __m128 {
    _mm_add_ps(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn sub(a: __m128, b: __m128) -> __m128 {
    _mm_sub_ps(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn mul(a: __m128, b: __m128) -> __m128 {
    _mm_mul_ps(a, b)
}

/// `crate::idct::row` for one row of coefficients: the sums of x = 0 to 3 and 4 to 7.
#[inline]
#[target_feature(enable = "sse4.1")]
fn row(coefs: &[i32; 8], k: &[__m128; 8]) -> [__m128; 2] {
    let [a, b, c, d, e, f, g, h] = *coefs;
    let [k0, k1, k2, k3, k4, k5, k6, k7] = *k;
    let low = _mm_cvtepi32_ps(_mm_setr_epi32(a, b, c, d));
    let high = _mm_cvtepi32_ps(_mm_setr_epi32(e, f, g, h));
    let even = mul(lane::<0x00>(low), k0);
    let even = add(even, mul(lane::<0xAA>(low), k2));
    let even = add(even, mul(lane::<0x00>(high), k4));
    let even = add(even, mul(lane::<0xAA>(high), k6));
    let odd = mul(lane::<0x55>(low), k1);
    let odd = add(odd, mul(lane::<0xFF>(low), k3));
    let odd = add(odd, mul(lane::<0x55>(high), k5));
    let odd = add(odd, mul(lane::<0xFF>(high), k7));
    let back = sub(even, odd);
    [add(even, odd), _mm_shuffle_ps::<0x1B>(back, back)]
}

/// `crate::idct::columns` for four of the eight lanes, `t` the first pass's rows there.
#[inline]
#[target_feature(enable = "sse4.1")]
fn columns(t: &[__m128; 8]) -> [__m128; 8] {
    let k =
        |v: usize, y: usize| _mm_set1_ps(K.get(v).and_then(|r| r.get(y)).copied().unwrap_or(0.0));
    let [t0, t1, t2, t3, t4, t5, t6, t7] = *t;
    let (p0, p4) = (mul(t0, k(0, 0)), mul(t4, k(0, 0)));
    let (ee0, ee1) = (add(p0, p4), sub(p0, p4));
    let eo0 = add(mul(t2, k(2, 0)), mul(t6, k(2, 1)));
    let eo1 = sub(mul(t2, k(2, 1)), mul(t6, k(2, 0)));
    let e = [add(ee0, eo0), add(ee1, eo1), sub(ee1, eo1), sub(ee0, eo0)];
    let o: [__m128; 4] = std::array::from_fn(|y| {
        let o = mul(t1, k(1, y));
        let o = add(o, mul(t3, k(3, y)));
        let o = add(o, mul(t5, k(5, y)));
        add(o, mul(t7, k(7, y)))
    });
    let [e0, e1, e2, e3] = e;
    let [o0, o1, o2, o3] = o;
    [
        add(e0, o0),
        add(e1, o1),
        add(e2, o2),
        add(e3, o3),
        sub(e3, o3),
        sub(e2, o2),
        sub(e1, o1),
        sub(e0, o0),
    ]
}

/// What rounding sums gives: lines of 16-bit integers, saturated, and the largest distance of
/// a sum from its integer.
struct Rounded {
    lines: [__m128i; 8],
    far: __m128,
}

/// `crate::idct`'s rounding of the eight lines of sums `low` (x = 0 to 3) and `high` (4 to 7).
#[inline]
#[target_feature(enable = "sse4.1")]
fn round(low: &[__m128; 8], high: &[__m128; 8]) -> Rounded {
    let abs = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFF));
    let zero = _mm_setzero_ps();
    let mut far = zero;
    // ROUNDPS to the nearest, and CVTPS2DQ in the rounding Rust assumes, round halves to even,
    // as adding and taking away `MAGIC` does for sums this size.
    let mut one = |s: __m128| {
        let r = _mm_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(s);
        far = _mm_max_ps(far, _mm_and_ps(sub(s, r), abs));
        _mm_cvtps_epi32(s)
    };
    let lines = std::array::from_fn(|y| {
        let l = one(low.get(y).copied().unwrap_or(zero));
        let h = one(high.get(y).copied().unwrap_or(zero));
        _mm_packs_epi32(l, h)
    });
    Rounded { lines, far }
}

/// The sums of a block of nothing but its DC term `f` and `corner` at (7, 7), as
/// `crate::idct::dc_and_corner` makes them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn corner(f: i32, corner: i32) -> [[__m128; 8]; 2] {
    let base = _mm_set1_ps(f as f32 * 0.125);
    let c = _mm_set1_ps(corner as f32);
    let half = |h: usize| {
        std::array::from_fn(|y| add(base, mul(c, load(CORNER.get(y).unwrap_or(&[0.0; 8]), h))))
    };
    [half(0), half(1)]
}

/// The sums of any block, as `crate::idct::general` makes them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn general(block: &[i32; 64], rows: u8) -> [[__m128; 8]; 2] {
    let k = K.map(|r| load(&r, 0));
    let zero = _mm_setzero_ps();
    let mut low = [zero; 8];
    let mut high = [zero; 8];
    for ((coefs, (l, h)), v) in block
        .as_chunks::<8>()
        .0
        .iter()
        .zip(low.iter_mut().zip(high.iter_mut()))
        .zip(0..8)
    {
        if rows & (1 << v) != 0 {
            [*l, *h] = row(coefs, &k);
        }
    }
    [columns(&low), columns(&high)]
}

/// The sums of a block of a few coefficients, as `crate::idct::sparse` makes them.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sparse(block: &Block) -> [[__m128; 8]; 2] {
    let zero = _mm_setzero_ps();
    let mut sums = [[zero; 8]; 2];
    let list = block.list.get(..block.count).unwrap_or_default();
    for (i, &at) in list.iter().enumerate() {
        let at = usize::from(at);
        let c = _mm_set1_ps(block.f.get(at).copied().unwrap_or(0) as f32);
        let basis = BASIS.get(at).map_or(&[][..], |b| b.as_chunks::<8>().0);
        for (h, half) in sums.iter_mut().enumerate() {
            for (s, b) in half.iter_mut().zip(basis) {
                let term = mul(c, load(b, h));
                *s = if i == 0 { term } else { add(*s, term) };
            }
        }
    }
    sums
}

/// Adds `lines` to the prediction in `dest`, or puts them there for an intra block.
#[inline]
#[target_feature(enable = "sse4.1")]
fn write(lines: &[__m128i; 8], dest: &mut Dest<'_>) {
    for (j, &line) in lines.iter().enumerate() {
        let at = dest.offset + j * dest.stride;
        let Some(out) = dest
            .data
            .get_mut(at..at + 8)
            .and_then(|o| <&mut [u8; 8]>::try_from(o).ok())
        else {
            return;
        };
        let sum = if dest.intra {
            line
        } else {
            let p = _mm_cvtsi64_si128(i64::from_le_bytes(*out));
            _mm_adds_epi16(_mm_cvtepu8_epi16(p), line)
        };
        *out = _mm_cvtsi128_si64(_mm_packus_epi16(sum, sum)).to_le_bytes();
    }
}

#[target_feature(enable = "sse4.1")]
pub(super) fn idct_add_sse41(block: &Block, dest: &mut Dest<'_>) -> bool {
    let margin = idct::margin(block.sum);
    let [low, high] = match way(block) {
        Way::Corner(f, 0) => {
            let v = _mm_set1_epi16(idct::dc(f).clamp(-256, 255) as i16);
            write(&[v; 8], dest);
            return true;
        }
        Way::Corner(f, c) => corner(f, c),
        Way::Sparse => sparse(block),
        Way::General => general(&block.f, block.rows),
    };
    let r = round(&low, &high);
    if _mm_movemask_ps(_mm_cmpge_ps(r.far, _mm_set1_ps(0.5 - margin))) != 0 {
        return false;
    }
    write(&r.lines, dest);
    true
}
