//! The complex FFT under CELT's inverse MDCT (RFC 6716, 4.3.7): 60 times a power of two
//! points, up to 480, held as separate real and imaginary arrays and worked on four values at a
//! time, as plain arrays of four floats the compiler turns into vector instructions.
//!
//! The transform is split as 3 by 5 by powers of two, the radix-3 and radix-5 stages outermost,
//! so every stage but the last joins sub-transforms of a multiple of four points, which run four
//! at a time; the last stage's 4-point transforms run on four of them at a time instead.
//!
//! Everything here takes `FMA`: with it true, each product added to something is fused with
//! the addition, rounded once (`crate::simd`); with it false, the product is rounded first.

use crate::simd::madd;

/// Four lanes of `f32`.
type V = [f32; 4];

#[inline(always)]
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline(always)]
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline(always)]
fn mul(a: V, b: V) -> V {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}

/// `a` times `b` plus `c`, lane by lane, fused with `FMA`.
#[inline(always)]
fn fmadd<const FMA: bool>(a: V, b: V, c: V) -> V {
    [
        madd::<FMA>(a[0], b[0], c[0]),
        madd::<FMA>(a[1], b[1], c[1]),
        madd::<FMA>(a[2], b[2], c[2]),
        madd::<FMA>(a[3], b[3], c[3]),
    ]
}

#[inline(always)]
fn neg(a: V) -> V {
    a.map(|x| -x)
}

#[inline(always)]
fn splat(v: f32) -> V {
    [v; 4]
}

/// A complex number in each of four lanes.
#[derive(Debug, Clone, Copy)]
struct C {
    re: V,
    im: V,
}

impl C {
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        Self {
            re: add(self.re, o.re),
            im: add(self.im, o.im),
        }
    }

    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        Self {
            re: sub(self.re, o.re),
            im: sub(self.im, o.im),
        }
    }

    #[inline(always)]
    fn mul<const FMA: bool>(self, o: Self) -> Self {
        Self {
            re: fmadd::<FMA>(self.re, o.re, neg(mul(self.im, o.im))),
            im: fmadd::<FMA>(self.re, o.im, mul(self.im, o.re)),
        }
    }

    #[inline(always)]
    fn scale(self, s: f32) -> Self {
        Self {
            re: mul(self.re, splat(s)),
            im: mul(self.im, splat(s)),
        }
    }

    /// `self` times `s` plus `o`.
    #[inline(always)]
    fn scale_add<const FMA: bool>(self, s: f32, o: Self) -> Self {
        Self {
            re: fmadd::<FMA>(self.re, splat(s), o.re),
            im: fmadd::<FMA>(self.im, splat(s), o.im),
        }
    }

    /// `i` times `self`.
    #[inline(always)]
    fn times_i(self) -> Self {
        Self {
            re: [-self.im[0], -self.im[1], -self.im[2], -self.im[3]],
            im: self.re,
        }
    }
}

/// One stage: its radix, the length of each sub-transform it joins (a multiple of four), and
/// for each input after the first, the twiddles of every position in them.
#[derive(Debug, Clone)]
struct Stage {
    radix: usize,
    m: usize,
    re: Vec<f32>,
    im: Vec<f32>,
}

/// The stages of the inverse FFT of one size.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    n: usize,
    /// For each place of [`inverse`]'s input, the input it holds: the last stage's 4-point
    /// transforms run four at a time, so input `j` of transform `4 g + l` sits at
    /// `16 g + 4 j + l`. Places no input fills hold `n`.
    inputs: Vec<usize>,
    /// Every stage but the last, innermost first.
    stages: Vec<Stage>,
}

/// The stages of the inverse FFT of `n` points, `n` being 60 times a power of two up to 480.
pub(crate) fn plan(n: usize) -> Plan {
    let mut factors = vec![3, 5];
    let mut rest = n / 15;
    if (rest.trailing_zeros()) % 2 == 1 {
        factors.push(2);
        rest /= 2;
    }
    while rest > 1 {
        factors.push(4);
        rest /= 4;
    }
    let mut stride = 1;
    let mut stages = Vec::new();
    for &p in factors.iter().take(factors.len() - 1) {
        let m = n / (stride * p);
        let (mut re, mut im) = (Vec::new(), Vec::new());
        for q in 1..p {
            for k in 0..m {
                let phase = 2.0 * std::f64::consts::PI * (q * k * stride) as f64 / n as f64;
                re.push(phase.cos() as f32);
                im.push(phase.sin() as f32);
            }
        }
        stages.push(Stage {
            radix: p,
            m,
            re,
            im,
        });
        stride *= p;
    }
    stages.reverse();
    // Leaf g's input starts at the sum of each stage's digit of g times the stride of the
    // input at that stage: the first stage's radix is the most significant digit.
    let starts: Vec<usize> = (0..n / 4)
        .map(|g| {
            let (mut at, mut stride, mut rest, mut size) = (0, 1, g, n / 4);
            for &p in factors.iter().take(factors.len() - 1) {
                size /= p;
                at += (rest / size) * stride;
                rest %= size;
                stride *= p;
            }
            at
        })
        .collect();
    let mut inputs = vec![n; scratch_len(n)];
    for (leaf, &start) in starts.iter().enumerate() {
        for j in 0..4 {
            let (i, at) = (start + j * (n / 4), (leaf / 4) * 16 + 4 * j + leaf % 4);
            if let Some(x) = inputs.get_mut(at) {
                *x = i;
            }
        }
    }
    Plan { n, inputs, stages }
}

/// The length of the buffers [`inverse`] works in: `n` rounded up to whole groups of four
/// 4-point transforms.
pub(crate) const fn scratch_len(n: usize) -> usize {
    n.div_ceil(16) * 16
}

impl Plan {
    /// For each place of [`inverse`]'s input, [`scratch_len`] of them, the input it holds, or
    /// `n` for a place none fills, which is never read into the outputs.
    pub(crate) fn inputs(&self) -> &[usize] {
        &self.inputs
    }
}

/// The unscaled inverse FFT, X(k) = sum of x(j) e^(2 pi i j k / n), of the `n` values of
/// `input`, a pair of real and imaginary arrays of [`scratch_len`] values each, holding them in
/// the places [`Plan::inputs`] says, into the first `n` values of `out`.
pub(crate) fn inverse(plan: &Plan, input: (&[f32], &[f32]), out: (&mut [f32], &mut [f32])) {
    inverse_with::<false>(plan, input, out);
}

/// [`inverse`], fused with `FMA`, inlined into its caller, so that a caller compiled for FMA
/// (`crate::simd`) compiles it for FMA too.
#[inline(always)]
pub(crate) fn inverse_with<const FMA: bool>(
    plan: &Plan,
    input: (&[f32], &[f32]),
    out: (&mut [f32], &mut [f32]),
) {
    let n = plan.n;
    let len = scratch_len(n);
    let (Some(w_re), Some(w_im)) = (input.0.get(..len), input.1.get(..len)) else {
        return;
    };
    let (Some(re), Some(im)) = (out.0.get_mut(..n), out.1.get_mut(..n)) else {
        return;
    };
    let joined = leaves::<FMA>((w_re, w_im), re, im, plan.stages.first());
    for stage in plan.stages.iter().skip(usize::from(joined)) {
        let size = stage.radix * stage.m;
        for (re, im) in re.chunks_exact_mut(size).zip(im.chunks_exact_mut(size)) {
            match stage.radix {
                2 => radix2::<FMA>(re, im, stage),
                3 => radix3::<FMA>(re, im, stage),
                4 => radix4::<FMA>(re, im, stage),
                _ => radix5::<FMA>(re, im, stage),
            }
        }
    }
}

/// The last stage: the 4-point inverse DFTs, four at a time from the places
/// [`Plan::inputs`] gives, each transform's four outputs written together; and with `next`, the radix-4 stage
/// joining them four at a time too, its twiddles `next` gives. Gives whether it ran that one.
#[inline(always)]
fn leaves<const FMA: bool>(
    w: (&[f32], &[f32]),
    re: &mut [f32],
    im: &mut [f32],
    next: Option<&Stage>,
) -> bool {
    let twiddles = next.filter(|s| s.radix == 4 && s.m == 4).and_then(|s| {
        let rows = |v: &[f32]| -> Option<[V; 3]> {
            let (rows, _) = v.as_chunks::<4>();
            Some([*rows.first()?, *rows.get(1)?, *rows.get(2)?])
        };
        Some((rows(&s.re)?, rows(&s.im)?))
    });
    let (w_re, _) = w.0.as_chunks::<16>();
    let (w_im, _) = w.1.as_chunks::<16>();
    let (out_re, rest_re) = re.as_chunks_mut::<16>();
    let (out_im, rest_im) = im.as_chunks_mut::<16>();
    let full = out_re.len();
    let groups = w_re
        .iter()
        .zip(w_im)
        .zip(out_re.iter_mut().zip(out_im.iter_mut()));
    for ((x_re, x_im), (re, im)) in groups {
        (*re, *im) = leaf::<FMA>(x_re, x_im, twiddles.as_ref());
    }
    if !rest_re.is_empty()
        && let (Some(x_re), Some(x_im)) = (w_re.get(full), w_im.get(full))
    {
        // A last group of fewer than four transforms, when n / 4 isn't a multiple of four.
        let (y_re, y_im) = leaf::<FMA>(x_re, x_im, None);
        let n = rest_re.len();
        rest_re.copy_from_slice(y_re.get(..n).unwrap_or_default());
        rest_im.copy_from_slice(y_im.get(..n).unwrap_or_default());
    }
    twiddles.is_some()
}

/// Four 4-point inverse DFTs, one in each lane of the rows of `x`, their outputs turned into
/// rows; then, with `twiddles`, a radix-4 butterfly across those rows.
#[inline(always)]
fn leaf<const FMA: bool>(
    x_re: &[f32; 16],
    x_im: &[f32; 16],
    twiddles: Option<&([V; 3], [V; 3])>,
) -> ([f32; 16], [f32; 16]) {
    let rows = |v: &[f32; 16]| -> [V; 4] {
        let [a, b, c, d] = v.as_chunks::<4>().0 else {
            return [[0.0; 4]; 4];
        };
        [*a, *b, *c, *d]
    };
    let (r, i) = (rows(x_re), rows(x_im));
    let x = |j: usize| C {
        re: r.get(j).copied().unwrap_or_default(),
        im: i.get(j).copied().unwrap_or_default(),
    };
    let y = dft4([x(0), x(1), x(2), x(3)]);
    // Transform l's outputs go to 4 l to 4 l + 3: the lanes turned into rows.
    let t_re = transpose([y[0].re, y[1].re, y[2].re, y[3].re]);
    let t_im = transpose([y[0].im, y[1].im, y[2].im, y[3].im]);
    let Some((tw_re, tw_im)) = twiddles else {
        return (t_re, t_im);
    };
    let (r, i) = (rows(&t_re), rows(&t_im));
    let a = |q: usize| {
        let x = C {
            re: r.get(q).copied().unwrap_or_default(),
            im: i.get(q).copied().unwrap_or_default(),
        };
        match q.checked_sub(1) {
            Some(t) => x.mul::<FMA>(C {
                re: tw_re.get(t).copied().unwrap_or_default(),
                im: tw_im.get(t).copied().unwrap_or_default(),
            }),
            None => x,
        }
    };
    let y = dft4([a(0), a(1), a(2), a(3)]);
    let join = |f: fn(&C) -> V| -> [f32; 16] {
        let [a, b, c, d] = [f(&y[0]), f(&y[1]), f(&y[2]), f(&y[3])];
        [
            a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1],
            d[2], d[3],
        ]
    };
    (join(|c| c.re), join(|c| c.im))
}

/// The 4-point inverse DFT of `x`, lane by lane.
#[inline(always)]
fn dft4(x: [C; 4]) -> [C; 4] {
    let [x0, x1, x2, x3] = x;
    let (s0, s1) = (x0.add(x2), x0.sub(x2));
    let (s2, s3) = (x1.add(x3), x1.sub(x3).times_i());
    [s0.add(s2), s1.add(s3), s0.sub(s2), s1.sub(s3)]
}

/// The 4 by 4 matrix of rows `v`, transposed and laid out row after row.
#[inline(always)]
fn transpose(v: [V; 4]) -> [f32; 16] {
    let [a, b, c, d] = v;
    [
        a[0], b[0], c[0], d[0], a[1], b[1], c[1], d[1], a[2], b[2], c[2], d[2], a[3], b[3], c[3],
        d[3],
    ]
}

/// Splits `v` into its first `P` rows of `m` values, each as groups of four.
fn rows<const P: usize>(v: &mut [f32], m: usize) -> [&mut [V]; P] {
    let mut rows = v.as_chunks_mut::<4>().0.chunks_exact_mut(m / 4);
    std::array::from_fn(|_| rows.next().unwrap_or_default())
}

/// The twiddles of a stage's inputs after the first, as groups of four.
fn twiddle_rows<const P: usize>(v: &[f32], m: usize) -> [&[V]; P] {
    let mut rows = v.as_chunks::<4>().0.chunks_exact(m / 4);
    std::array::from_fn(|_| rows.next().unwrap_or_default())
}

#[inline(always)]
fn radix2<const FMA: bool>(re: &mut [f32], im: &mut [f32], stage: &Stage) {
    let [r0, r1] = rows::<2>(re, stage.m);
    let [i0, i1] = rows::<2>(im, stage.m);
    let [t_re] = twiddle_rows::<1>(&stage.re, stage.m);
    let [t_im] = twiddle_rows::<1>(&stage.im, stage.m);
    let all = r0
        .iter_mut()
        .zip(i0.iter_mut())
        .zip(r1.iter_mut().zip(i1.iter_mut()));
    for (((r0, i0), (r1, i1)), (t_re, t_im)) in all.zip(t_re.iter().zip(t_im)) {
        let a0 = C { re: *r0, im: *i0 };
        let a1 = C { re: *r1, im: *i1 }.mul::<FMA>(C {
            re: *t_re,
            im: *t_im,
        });
        let (y0, y1) = (a0.add(a1), a0.sub(a1));
        (*r0, *i0, *r1, *i1) = (y0.re, y0.im, y1.re, y1.im);
    }
}

#[inline(always)]
fn radix3<const FMA: bool>(re: &mut [f32], im: &mut [f32], stage: &Stage) {
    let half_sqrt3 = (0.75f64).sqrt() as f32;
    let [r0, r1, r2] = rows::<3>(re, stage.m);
    let [i0, i1, i2] = rows::<3>(im, stage.m);
    let [t1_re, t2_re] = twiddle_rows::<2>(&stage.re, stage.m);
    let [t1_im, t2_im] = twiddle_rows::<2>(&stage.im, stage.m);
    let x = r0.iter_mut().zip(i0.iter_mut());
    let x = x.zip(r1.iter_mut().zip(i1.iter_mut()));
    let x = x.zip(r2.iter_mut().zip(i2.iter_mut()));
    let t = t1_re.iter().zip(t1_im).zip(t2_re.iter().zip(t2_im));
    for ((((r0, i0), (r1, i1)), (r2, i2)), ((t1r, t1i), (t2r, t2i))) in x.zip(t) {
        let a0 = C { re: *r0, im: *i0 };
        let a1 = C { re: *r1, im: *i1 }.mul::<FMA>(C { re: *t1r, im: *t1i });
        let a2 = C { re: *r2, im: *i2 }.mul::<FMA>(C { re: *t2r, im: *t2i });
        let sum = a1.add(a2);
        let diff = a1.sub(a2).scale(half_sqrt3).times_i();
        let mid = sum.scale_add::<FMA>(-0.5, a0);
        let (y0, y1, y2) = (a0.add(sum), mid.add(diff), mid.sub(diff));
        (*r0, *i0, *r1, *i1, *r2, *i2) = (y0.re, y0.im, y1.re, y1.im, y2.re, y2.im);
    }
}

#[inline(always)]
fn radix4<const FMA: bool>(re: &mut [f32], im: &mut [f32], stage: &Stage) {
    let [r0, r1, r2, r3] = rows::<4>(re, stage.m);
    let [i0, i1, i2, i3] = rows::<4>(im, stage.m);
    let [t1_re, t2_re, t3_re] = twiddle_rows::<3>(&stage.re, stage.m);
    let [t1_im, t2_im, t3_im] = twiddle_rows::<3>(&stage.im, stage.m);
    let x = r0.iter_mut().zip(i0.iter_mut());
    let x = x.zip(r1.iter_mut().zip(i1.iter_mut()));
    let x = x.zip(r2.iter_mut().zip(i2.iter_mut()));
    let x = x.zip(r3.iter_mut().zip(i3.iter_mut()));
    let t = t1_re.iter().zip(t1_im).zip(t2_re.iter().zip(t2_im));
    let t = t.zip(t3_re.iter().zip(t3_im));
    for (((((r0, i0), (r1, i1)), (r2, i2)), (r3, i3)), (((t1r, t1i), (t2r, t2i)), (t3r, t3i))) in
        x.zip(t)
    {
        let a0 = C { re: *r0, im: *i0 };
        let a1 = C { re: *r1, im: *i1 }.mul::<FMA>(C { re: *t1r, im: *t1i });
        let a2 = C { re: *r2, im: *i2 }.mul::<FMA>(C { re: *t2r, im: *t2i });
        let a3 = C { re: *r3, im: *i3 }.mul::<FMA>(C { re: *t3r, im: *t3i });
        let (s0, s1) = (a0.add(a2), a0.sub(a2));
        let (s2, s3) = (a1.add(a3), a1.sub(a3).times_i());
        let (y0, y1, y2, y3) = (s0.add(s2), s1.add(s3), s0.sub(s2), s1.sub(s3));
        (*r0, *i0, *r1, *i1) = (y0.re, y0.im, y1.re, y1.im);
        (*r2, *i2, *r3, *i3) = (y2.re, y2.im, y3.re, y3.im);
    }
}

#[inline(always)]
fn radix5<const FMA: bool>(re: &mut [f32], im: &mut [f32], stage: &Stage) {
    let tau = 2.0 * std::f64::consts::PI / 5.0;
    let (c1, s1) = (tau.cos() as f32, tau.sin() as f32);
    let (c2, s2) = ((2.0 * tau).cos() as f32, (2.0 * tau).sin() as f32);
    let m = stage.m;
    let [r0, r1, r2, r3, r4] = rows::<5>(re, m);
    let [i0, i1, i2, i3, i4] = rows::<5>(im, m);
    let [t1_re, t2_re, t3_re, t4_re] = twiddle_rows::<4>(&stage.re, m);
    let [t1_im, t2_im, t3_im, t4_im] = twiddle_rows::<4>(&stage.im, m);
    let x = r0.iter_mut().zip(i0.iter_mut());
    let x = x.zip(r1.iter_mut().zip(i1.iter_mut()));
    let x = x.zip(r2.iter_mut().zip(i2.iter_mut()));
    let x = x.zip(r3.iter_mut().zip(i3.iter_mut()));
    let x = x.zip(r4.iter_mut().zip(i4.iter_mut()));
    let t = t1_re.iter().zip(t1_im).zip(t2_re.iter().zip(t2_im));
    let t = t.zip(t3_re.iter().zip(t3_im)).zip(t4_re.iter().zip(t4_im));
    for (x, t) in x.zip(t) {
        let ((((x0, x1), x2), x3), x4) = x;
        let (((t1, t2), t3), t4) = t;
        let c = |(r, i): (&mut V, &mut V)| C { re: *r, im: *i };
        let w = |(r, i): (&V, &V)| C { re: *r, im: *i };
        let a0 = C {
            re: *x0.0,
            im: *x0.1,
        };
        let a1 = c((&mut *x1.0, &mut *x1.1)).mul::<FMA>(w(t1));
        let a2 = c((&mut *x2.0, &mut *x2.1)).mul::<FMA>(w(t2));
        let a3 = c((&mut *x3.0, &mut *x3.1)).mul::<FMA>(w(t3));
        let a4 = c((&mut *x4.0, &mut *x4.1)).mul::<FMA>(w(t4));
        let (sum1, diff1) = (a1.add(a4), a1.sub(a4));
        let (sum2, diff2) = (a2.add(a3), a2.sub(a3));
        let r_1 = sum2.scale_add::<FMA>(c2, sum1.scale_add::<FMA>(c1, a0));
        let i_1 = diff2.scale_add::<FMA>(s2, diff1.scale(s1)).times_i();
        let r_2 = sum2.scale_add::<FMA>(c1, sum1.scale_add::<FMA>(c2, a0));
        let i_2 = diff2.scale_add::<FMA>(-s1, diff1.scale(s2)).times_i();
        let y0 = a0.add(sum1).add(sum2);
        let (y1, y4) = (r_1.add(i_1), r_1.sub(i_1));
        let (y2, y3) = (r_2.add(i_2), r_2.sub(i_2));
        (*x0.0, *x0.1, *x1.0, *x1.1, *x2.0, *x2.1) = (y0.re, y0.im, y1.re, y1.im, y2.re, y2.im);
        (*x3.0, *x3.1, *x4.0, *x4.1) = (y3.re, y3.im, y4.re, y4.im);
    }
}

#[cfg(test)]
mod tests;
