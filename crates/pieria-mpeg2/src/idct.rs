//! The inverse DCT (H.262 7.5 and Annex A), computed to give Annex A's saturated
//! mathematical integer-number IDCT itself: the real-number transform rounded to the nearest
//! integer, halves away from zero, and saturated to [-256, 255] (`docs/decisions/mpeg2-idct.md`).
//!
//! The transform is separable, rows first, then columns, each the sum of its coefficients times
//! the basis values, in single-precision floating point. Its error is bounded: each of the at
//! most 17 roundings between a coefficient and a sample (the basis values', each product's and
//! each sum's) is within 2^-24 of the value rounded, and no basis product exceeds 0.2405 in
//! magnitude, so a sample is within `17 * 2^-24 * 0.2405 * Σ|F|` of the real transform, under
//! [`MARGIN`] times the block's sum of coefficient magnitudes. A sample that far or less from a
//! half could round either way, so it is computed again in double precision, where a sum within
//! 10^-10 of a half is taken as the half it is: quantised coefficients make exact halves often,
//! as the basis values of rows and columns 0 and 4 multiply to ±1/8. Rows of coefficients that
//! are all zero are passed over, and blocks with coefficients only in their top row, only in
//! their left column, or only at (0, 0) and (7, 7) take fewer steps.

/// `0.5 * C(u) * cos((2x + 1)uπ/16)` for u (rows) and x (columns), with C(0) = 1/√2: the
/// one-dimensional basis, so a block's samples are `Σ F[v][u] * K[u][x] * K[v][y]`. The
/// values are `0.5 * cos(kπ/16)` for k = 1 to 7, rounded to single precision.
const K: [[f32; 8]; 8] = {
    const A: f32 = 0.353_553_38; // k = 4, and C(0) / 2
    const C1: f32 = 0.490_392_63;
    const C2: f32 = 0.461_939_75;
    const C3: f32 = 0.415_734_8;
    const C5: f32 = 0.277_785_12;
    const C6: f32 = 0.191_341_71;
    const C7: f32 = 0.097_545_16;
    [
        [A, A, A, A, A, A, A, A],
        [C1, C3, C5, C7, -C7, -C5, -C3, -C1],
        [C2, C6, -C6, -C2, -C2, -C6, C6, C2],
        [C3, -C7, -C1, -C5, C5, C1, C7, -C3],
        [A, -A, -A, A, A, -A, -A, A],
        [C5, -C1, C7, C3, -C3, -C7, C1, -C5],
        [C6, -C2, C2, -C6, -C6, C2, -C2, C6],
        [C7, -C5, C3, -C1, C1, -C3, C5, -C7],
    ]
};

/// [`K`] in double precision: `√2/4` and `0.5 * cos(kπ/16)` for k = 1 to 7.
const K64: [[f64; 8]; 8] = {
    const A: f64 = 0.353_553_390_593_273_8;
    const C1: f64 = 0.490_392_640_201_615_2;
    const C2: f64 = 0.461_939_766_255_643_37;
    const C3: f64 = 0.415_734_806_151_272_6;
    const C5: f64 = 0.277_785_116_509_801_14;
    const C6: f64 = 0.191_341_716_182_544_92;
    const C7: f64 = 0.097_545_161_008_064_17;
    [
        [A, A, A, A, A, A, A, A],
        [C1, C3, C5, C7, -C7, -C5, -C3, -C1],
        [C2, C6, -C6, -C2, -C2, -C6, C6, C2],
        [C3, -C7, -C1, -C5, C5, C1, C7, -C3],
        [A, -A, -A, A, A, -A, -A, A],
        [C5, -C1, C7, C3, -C3, -C7, C1, -C5],
        [C6, -C2, C2, -C6, -C6, C2, -C2, C6],
        [C7, -C5, C3, -C1, C1, -C3, C5, -C7],
    ]
};

/// How far a single-precision sample may be from the real transform, for each unit of the
/// block's sum of coefficient magnitudes: `17 * 2^-24 * 0.2405` is 2.44e-7, rounded up.
const MARGIN: f32 = 3e-7;

/// How far from a half a double-precision sum may lie and still be the half it stands for.
const TIE: f64 = 1e-10;

/// `v` rounded to the nearest integer, halves away from zero: one instruction on aarch64; on
/// other processors, whose baseline lacks one, by truncating `|v| + 0.5`.
#[inline(always)]
fn nearest(v: f32) -> f32 {
    #[cfg(target_arch = "aarch64")]
    {
        v.round()
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        (((v.abs() + 0.5) as i32) as f32).copysign(v)
    }
}

/// Rounds each of `sums` to the nearest integer, halves away from zero, saturated to
/// [-256, 255], into `out`, and gives a bit for each sum that lies within `margin` of a half,
/// whose rounding single precision can't settle.
#[inline]
fn round(sums: &[f32; 8], margin: f32, out: &mut [i32]) -> u8 {
    let limit = 0.5 - margin;
    let mut any = false;
    for (o, &s) in out.iter_mut().zip(sums) {
        let r = nearest(s);
        any |= (s - r).abs() >= limit;
        *o = (r as i32).clamp(-256, 255);
    }
    if !any {
        return 0;
    }
    sums.iter().zip(0..8).fold(0, |near, (&s, bit)| {
        near | u8::from((s - nearest(s)).abs() >= limit) << bit
    })
}

/// `F / 8` rounded to the nearest integer, halves away from zero: the transform of a block
/// holding only its DC term `F`.
#[inline]
fn dc(f: i32) -> i32 {
    let r = (f.abs() + 4) >> 3;
    if f < 0 { -r } else { r }
}

/// Transforms `block` (row by row, `rows` and `cols` marking the rows and columns that hold a
/// nonzero coefficient, `sum` the sum of the coefficients' magnitudes) into `out`, the samples
/// row by row.
pub(crate) fn idct(block: &[i32; 64], rows: u8, cols: u8, sum: i32, out: &mut [i32; 64]) {
    let margin = MARGIN * sum as f32 + 1e-6;
    let corners = rows & !0x81 == 0 && cols & !0x81 == 0;
    let (first, last) = (
        block.first().copied().unwrap_or(0),
        block.last().copied().unwrap_or(0),
    );
    // Nothing but the DC term and the (7, 7) mismatch control so often sets.
    let dc_only =
        corners && (block.get(7).copied().unwrap_or(0) | block.get(56).copied().unwrap_or(0)) == 0;
    let mut near = [0u8; 8];
    if dc_only {
        dc_and_corner(first, last, margin, out, &mut near);
    } else if rows == 1 {
        top_row(block, margin, out, &mut near);
    } else if cols == 1 {
        left_column(block, margin, out, &mut near);
    } else {
        general(block, rows, margin, out, &mut near);
    }
    if u64::from_ne_bytes(near) == 0 {
        return;
    }
    for (y, &bits) in near.iter().enumerate() {
        for x in (0..8).filter(|x| bits & (1 << x) != 0) {
            if let Some(o) = out.get_mut(y * 8 + x) {
                *o = precise(block, rows, x, y);
            }
        }
    }
}

/// `a * b + c`: fused into one rounding where every processor of the architecture has the
/// instruction (aarch64), two elsewhere. Either is within [`MARGIN`]'s bound, and every sample
/// near enough a half for the difference to matter is computed again in double precision, so
/// the samples come out the same on every processor.
#[inline(always)]
fn madd(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(target_arch = "aarch64")]
    {
        a.mul_add(b, c)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        a * b + c
    }
}

/// `tmp = Σ_u coefs[u] K[u]`: one row's first pass.
#[inline]
fn row_pass(coefs: &[i32], tmp: &mut [f32; 8]) {
    for (&c, basis) in coefs.iter().zip(&K) {
        let c = c as f32;
        for (t, &k) in tmp.iter_mut().zip(basis) {
            *t = madd(c, k, *t);
        }
    }
}

/// A block whose coefficients are all in its top row: every row of samples is that row's
/// first pass times `K[0][y]`, the same for every y.
fn top_row(block: &[i32; 64], margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    let mut tmp = [0f32; 8];
    row_pass(block.get(..8).unwrap_or_default(), &mut tmp);
    let line = tmp.map(|t| t * K[0][0]);
    let (first, rest) = out.split_at_mut(8);
    let bits = round(&line, margin, first);
    for r in rest.as_chunks_mut::<8>().0 {
        r.copy_from_slice(first);
    }
    near.fill(bits);
}

/// A block whose coefficients are all in its left column: every column of samples is the
/// same, `Σ_v F[v][0] K[0][x] K[v][y]` for each y.
fn left_column(block: &[i32; 64], margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    let mut column = [0f32; 8];
    for (c, basis) in block.iter().step_by(8).zip(&K) {
        if *c != 0 {
            let c = *c as f32 * K[0][0];
            for (s, &k) in column.iter_mut().zip(basis) {
                *s = madd(c, k, *s);
            }
        }
    }
    let mut values = [0i32; 8];
    let bits = round(&column, margin, &mut values);
    for ((r, &v), (n, bit)) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&values)
        .zip(near.iter_mut().zip(0..8))
    {
        r.fill(v);
        *n = if bits & (1 << bit) != 0 { 0xFF } else { 0 };
    }
}

/// Any block: rows first, then columns, the second pass split into the basis rows of even
/// and odd v, as `K[v][7 - y] = (-1)^v K[v][y]` lets each pair of output rows share them. Rows
/// of zeros are passed over; so is a bottom row holding nothing but mismatch control's ±1 at
/// (7, 7), whose basis is added at the end instead.
fn general(block: &[i32; 64], rows: u8, margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    let last = block.get(56..63).unwrap_or_default();
    let corner = block.last().copied().unwrap_or(0);
    let alone = corner.abs() == 1 && last.iter().all(|&c| c == 0);
    let rows = if alone { rows & 0x7F } else { rows };
    // Rows pass: `tmp[v][x] = Σ_u F[v][u] K[u][x]`.
    let mut tmp = [[0f32; 8]; 8];
    for ((t, coefs), v) in tmp.iter_mut().zip(block.as_chunks::<8>().0).zip(0..8) {
        if rows & (1 << v) != 0 {
            row_pass(coefs, t);
        }
    }
    // Columns pass, `f[y] = Σ_v tmp[v] K[v][y]`: for y = 0 to 3, the even rows' share and the
    // odd rows' share, then f[y] = even + odd and f[7 - y] = even - odd.
    let mut even = [[0f32; 8]; 4];
    let mut odd = [[0f32; 8]; 4];
    let pairs = tmp.as_chunks::<2>().0.iter().zip(K.as_chunks::<2>().0);
    for (([te, to], [ke, ko]), pair) in pairs.zip(0..4) {
        if rows & (3 << (2 * pair)) == 0 {
            continue;
        }
        for (((e, o), &ke), &ko) in even.iter_mut().zip(odd.iter_mut()).zip(ke).zip(ko) {
            for (((e, o), &te), &to) in e.iter_mut().zip(o.iter_mut()).zip(te).zip(to) {
                *e = madd(te, ke, *e);
                *o = madd(to, ko, *o);
            }
        }
    }
    let corner = if alone { corner as f32 } else { 0.0 };
    let (upper, lower) = out.as_chunks_mut::<8>().0.split_at_mut(4);
    let (near_upper, near_lower) = near.split_at_mut(4);
    let (corner_upper, corner_lower) = CORNER.split_at(4);
    let lines = upper.iter_mut().zip(lower.iter_mut().rev());
    let flags = near_upper.iter_mut().zip(near_lower.iter_mut().rev());
    let corners = corner_upper.iter().zip(corner_lower.iter().rev());
    for ((((u, l), (nu, nl)), (e, o)), (cu, cl)) in
        lines.zip(flags).zip(even.iter().zip(&odd)).zip(corners)
    {
        let mut top = [0f32; 8];
        let mut bottom = [0f32; 8];
        let shares = e.iter().zip(o).zip(cu.iter().zip(cl));
        for ((t, b), ((&e, &o), (&cu, &cl))) in top.iter_mut().zip(bottom.iter_mut()).zip(shares) {
            *t = madd(corner, cu, e + o);
            *b = madd(corner, cl, e - o);
        }
        *nu = round(&top, margin, u);
        *nl = round(&bottom, margin, l);
    }
}

/// Sample (x, y) in double precision, a sum within [`TIE`] of a half taken as that half.
fn precise(block: &[i32; 64], rows: u8, x: usize, y: usize) -> i32 {
    let mut s = 0f64;
    for ((coefs, ky), v) in block.as_chunks::<8>().0.iter().zip(&K64).zip(0..8) {
        if rows & (1 << v) == 0 {
            continue;
        }
        let mut t = 0f64;
        for (&c, ku) in coefs.iter().zip(&K64) {
            t += f64::from(c) * ku.get(x).copied().unwrap_or(0.0);
        }
        s += t * ky.get(y).copied().unwrap_or(0.0);
    }
    let whole = s.abs().floor();
    let tie = (s.abs() - whole - 0.5).abs() < TIE;
    let magnitude = if tie { whole + 1.0 } else { s.abs().round() };
    (magnitude.copysign(s) as i32).clamp(-256, 255)
}

/// `K[7]` times `k`.
const fn times(k: f32) -> [f32; 8] {
    let r = K[7];
    [
        k * r[0],
        k * r[1],
        k * r[2],
        k * r[3],
        k * r[4],
        k * r[5],
        k * r[6],
        k * r[7],
    ]
}

/// `K[7][x] * K[7][y]` for every (y, x): the basis of the coefficient at (7, 7).
const CORNER: [[f32; 8]; 8] = {
    let r = K[7];
    [
        times(r[0]),
        times(r[1]),
        times(r[2]),
        times(r[3]),
        times(r[4]),
        times(r[5]),
        times(r[6]),
        times(r[7]),
    ]
};

/// A block holding only its DC term `f` and `corner` at (7, 7), as mismatch control often
/// leaves one. With no corner it is exact: `f / 8` rounded.
fn dc_and_corner(f: i32, corner: i32, margin: f32, out: &mut [i32; 64], near: &mut [u8; 8]) {
    if corner == 0 {
        out.fill(dc(f).clamp(-256, 255));
        return;
    }
    let (base, corner) = (f as f32 * 0.125, corner as f32);
    for ((o, c), n) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(&CORNER)
        .zip(near.iter_mut())
    {
        let mut line = [0f32; 8];
        for (l, &c) in line.iter_mut().zip(c) {
            *l = base + corner * c;
        }
        *n = round(&line, margin, o);
    }
}

#[cfg(test)]
mod tests;
