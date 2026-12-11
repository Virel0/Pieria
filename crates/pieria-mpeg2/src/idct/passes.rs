//! The inverse DCT's general and sparse ways in single precision (`docs/decisions/mpeg2-idct.md`):
//! each the twin of the code `crate::simd` runs with vector instructions, which takes the same
//! operations in the same order.

use std::sync::LazyLock;

use super::{K, round};

/// Any block, rows first, then columns, each pass an 8-point transform split by symmetry:
/// `K[u][7 - x] = (-1)^u K[u][x]`, so the even and the odd u's shares of x and 7 - x are the
/// same, added for x and subtracted for 7 - x. Rows of zeros are passed over. Every sample takes
/// at most 12 roundings this way (see `super::MARGIN`).
pub(crate) fn general(
    block: &[i32; 64],
    rows: u8,
    margin: f32,
    out: &mut [i32; 64],
    near: &mut [u8; 8],
) {
    let mut tmp = [[0f32; 8]; 8];
    for ((t, coefs), v) in tmp.iter_mut().zip(block.as_chunks::<8>().0).zip(0..8) {
        if rows & (1 << v) != 0 {
            row(coefs, t);
        }
    }
    let mut sums = [[0f32; 8]; 8];
    columns(&tmp, &mut sums);
    for ((o, s), n) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&sums)
        .zip(near.iter_mut())
    {
        *n = round(s, margin, o);
    }
}

/// The first four values of `r`.
const fn first4(r: [f32; 8]) -> [f32; 4] {
    let [a, b, c, d, ..] = r;
    [a, b, c, d]
}

/// `acc + c * k` in each of four lanes.
#[inline(always)]
fn mac4(mut acc: [f32; 4], c: f32, k: [f32; 4]) -> [f32; 4] {
    for (a, k) in acc.iter_mut().zip(k) {
        *a += c * k;
    }
    acc
}

/// One row's first pass, `t[x] = Σ_u c[u] K[u][x]`: for x = 0 to 3 the even u's share `e`
/// and the odd u's `o`, each summed in order of u, then `t[x] = e + o` and `t[7 - x] = e - o`.
#[inline]
pub(crate) fn row(coefs: &[i32; 8], t: &mut [f32; 8]) {
    let [c0, c1, c2, c3, c4, c5, c6, c7] = coefs.map(|c| c as f32);
    let [k0, k1, k2, k3, k4, k5, k6, k7] = K.map(first4);
    let e = mac4(mac4(mac4(k0.map(|k| c0 * k), c2, k2), c4, k4), c6, k6);
    let o = mac4(mac4(mac4(k1.map(|k| c1 * k), c3, k3), c5, k5), c7, k7);
    let (low, high) = t.split_at_mut(4);
    for ((l, &e), &o) in low.iter_mut().zip(&e).zip(&o) {
        *l = e + o;
    }
    for ((h, &e), &o) in high.iter_mut().rev().zip(&e).zip(&o) {
        *h = e - o;
    }
}

/// Eight lanes of single precision, a row of samples.
type Lanes = [f32; 8];

/// `a * k` in every lane.
#[inline(always)]
fn mul(a: &Lanes, k: f32) -> Lanes {
    a.map(|a| a * k)
}

/// `a + b` lane by lane.
#[inline(always)]
fn add(a: &Lanes, b: &Lanes) -> Lanes {
    let mut r = *a;
    for (r, &b) in r.iter_mut().zip(b) {
        *r += b;
    }
    r
}

/// `a - b` lane by lane.
#[inline(always)]
fn sub(a: &Lanes, b: &Lanes) -> Lanes {
    let mut r = *a;
    for (r, &b) in r.iter_mut().zip(b) {
        *r -= b;
    }
    r
}

/// The second pass over the first's rows `t`, `s[y] = Σ_v t[v] K[v][y]`, every x at once: the
/// even v's share of y split again by `K[v][3 - y] = ±K[v][y]` for even v, and the odd v's
/// summed in order of v.
#[inline]
pub(crate) fn columns(t: &[Lanes; 8], s: &mut [Lanes; 8]) {
    let [[a, ..], k1, [c2, c6, ..], k3, _, k5, _, k7] = K;
    let [t0, t1, t2, t3, t4, t5, t6, t7] = t;
    let (p0, p4) = (mul(t0, a), mul(t4, a));
    let (ee0, ee1) = (add(&p0, &p4), sub(&p0, &p4));
    let eo0 = add(&mul(t2, c2), &mul(t6, c6));
    let eo1 = sub(&mul(t2, c6), &mul(t6, c2));
    let [e0, e1, e2, e3] = [
        add(&ee0, &eo0),
        add(&ee1, &eo1),
        sub(&ee1, &eo1),
        sub(&ee0, &eo0),
    ];
    let mut o = [[0f32; 8]; 4];
    let ks = first4(k1)
        .into_iter()
        .zip(first4(k3))
        .zip(first4(k5))
        .zip(first4(k7));
    for (o, (((k1, k3), k5), k7)) in o.iter_mut().zip(ks) {
        let sum = add(&mul(t1, k1), &mul(t3, k3));
        *o = add(&add(&sum, &mul(t5, k5)), &mul(t7, k7));
    }
    let [o0, o1, o2, o3] = o;
    *s = [
        add(&e0, &o0),
        add(&e1, &o1),
        add(&e2, &o2),
        add(&e3, &o3),
        sub(&e3, &o3),
        sub(&e2, &o2),
        sub(&e1, &o1),
        sub(&e0, &o0),
    ];
}

/// The most coefficients [`sparse`] takes: its sums then take at most 11 roundings (see
/// `super::MARGIN`).
pub(crate) const SPARSE: usize = 8;

/// `K[u][x] * K[v][y]` for each coefficient (v, u), at `v * 8 + u`, and each sample (y, x), at
/// `y * 8 + x`: the coefficient's basis, its samples for a coefficient of 1. Built on first use.
pub(crate) static BASIS: LazyLock<[[f32; 64]; 64]> = LazyLock::new(|| {
    let mut b = [[0f32; 64]; 64];
    for (coefficients, kv) in b.chunks_mut(8).zip(&K) {
        for (basis, ku) in coefficients.iter_mut().zip(&K) {
            for (line, &kvy) in basis.chunks_mut(8).zip(kv) {
                for (s, &kux) in line.iter_mut().zip(ku) {
                    *s = kux * kvy;
                }
            }
        }
    }
    b
});

/// A block with at most [`SPARSE`] nonzero coefficients, at the places `list` gives: each
/// sample the sum, in the list's order, of each coefficient times its basis.
pub(crate) fn sparse(
    block: &[i32; 64],
    list: &[u8],
    margin: f32,
    out: &mut [i32; 64],
    near: &mut [u8; 8],
) {
    let basis = &*BASIS;
    let mut sums = [0f32; 64];
    let mut terms = list.iter().map(|&at| {
        let at = usize::from(at);
        let c = block.get(at).copied().unwrap_or(0) as f32;
        (c, basis.get(at).unwrap_or(&[0.0; 64]))
    });
    if let Some((c, b)) = terms.next() {
        for (s, &b) in sums.iter_mut().zip(b) {
            *s = c * b;
        }
    }
    for (c, b) in terms {
        for (s, &b) in sums.iter_mut().zip(b) {
            *s += c * b;
        }
    }
    let lines = sums.as_chunks::<8>().0;
    for ((o, l), n) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(lines)
        .zip(near.iter_mut())
    {
        *n = round(l, margin, o);
    }
}
