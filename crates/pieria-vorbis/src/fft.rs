//! The complex FFT the inverse MDCT runs on: unnormalized, in the inverse direction
//! e^(+2πi nk/L), on inputs already in bit-reversed order, L a power of two from 16 up. The
//! first two radix-2 stages, whose twiddles are 1 and i, run as one pass without multiplying;
//! the rest run two stages at a time where they can (radix 4), so the data is passed over half
//! as often. Those passes go four butterflies at a time through arrays of four, which the
//! compiler turns into vector instructions with the same arithmetic, so the same bits.

use std::f64::consts::PI;

/// One pass over the data.
#[derive(Debug, Clone)]
enum Pass {
    /// One radix-2 stage of butterflies `s` apart... `s` long, with twiddles e^(2πi j/s) for j
    /// below s/2, real parts then imaginary.
    Radix2 { s: usize, w: (Vec<f32>, Vec<f32>) },
    /// Two radix-2 stages at once, of sizes s/2 and s, with twiddles e^(2πi j/s) and
    /// e^(2πi 2j/s) for j below s/4.
    Radix4 {
        s: usize,
        w1: (Vec<f32>, Vec<f32>),
        w2: (Vec<f32>, Vec<f32>),
    },
}

/// An FFT of one size.
#[derive(Debug, Clone)]
pub struct Fft {
    passes: Vec<Pass>,
}

impl Fft {
    /// The FFT of `l` points, a power of two from 16 up.
    pub fn new(l: usize) -> Self {
        let twiddles = |s: usize, count: usize, step: usize| -> (Vec<f32>, Vec<f32>) {
            (0..count)
                .map(|j| {
                    let a = 2.0 * PI * (j * step) as f64 / s as f64;
                    (a.cos() as f32, a.sin() as f32)
                })
                .unzip()
        };
        let mut passes = Vec::new();
        let mut done = 4;
        if (l.trailing_zeros() - 2) % 2 == 1 {
            passes.push(Pass::Radix2 {
                s: 8,
                w: twiddles(8, 4, 1),
            });
            done = 8;
        }
        while done < l {
            let s = done * 4;
            passes.push(Pass::Radix4 {
                s,
                w1: twiddles(s, s / 4, 1),
                w2: twiddles(s, s / 4, 2),
            });
            done = s;
        }
        Self { passes }
    }

    /// Transforms `re` and `im`, `l` values each in bit-reversed order, in place.
    pub fn run(&self, re: &mut [f32], im: &mut [f32]) {
        first_two(re, im);
        self.run_after_first_two(re, im);
    }

    /// [`Fft::run`] on data that has had its first two stages already, as the inverse MDCT
    /// does along with its first rotation.
    #[inline(always)]
    pub(crate) fn run_after_first_two(&self, re: &mut [f32], im: &mut [f32]) {
        for pass in &self.passes {
            match pass {
                Pass::Radix2 { s, w } => radix2(re, im, *s, w),
                Pass::Radix4 { s, w1, w2 } => radix4(re, im, *s, w1, w2),
            }
        }
    }
}

/// Stages 1 and 2: twiddles 1, then 1 and i.
fn first_two(re: &mut [f32], im: &mut [f32]) {
    for (r, i) in re
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(im.as_chunks_mut::<4>().0)
    {
        let [r0, r1, r2, r3] = r;
        let [i0, i1, i2, i3] = i;
        let (a0r, a0i, a1r, a1i) = (*r0 + *r1, *i0 + *i1, *r0 - *r1, *i0 - *i1);
        let (a2r, a2i, a3r, a3i) = (*r2 + *r3, *i2 + *i3, *r2 - *r3, *i2 - *i3);
        (*r0, *i0, *r2, *i2) = (a0r + a2r, a0i + a2i, a0r - a2r, a0i - a2i);
        // a3 times i is (-a3i, a3r).
        (*r1, *i1, *r3, *i3) = (a1r - a3i, a1i + a3r, a1r + a3i, a1i - a3r);
    }
}

/// Four lanes of values, which the compiler turns into vector instructions where the processor
/// has them. Every operation is the scalar one lane by lane, so the results are the same bits.
pub(crate) type Lanes = [f32; 4];

/// `f` applied lane by lane.
#[inline(always)]
fn zip_with(a: Lanes, b: Lanes, f: impl Fn(f32, f32) -> f32) -> Lanes {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a, b);
    [f(a0, b0), f(a1, b1), f(a2, b2), f(a3, b3)]
}

#[inline(always)]
pub(crate) fn add(a: Lanes, b: Lanes) -> Lanes {
    zip_with(a, b, |x, y| x + y)
}

#[inline(always)]
pub(crate) fn sub(a: Lanes, b: Lanes) -> Lanes {
    zip_with(a, b, |x, y| x - y)
}

#[inline(always)]
pub(crate) fn mul(a: Lanes, b: Lanes) -> Lanes {
    zip_with(a, b, |x, y| x * y)
}

/// (`r` + i`i`) times (`c` + i`s`), as (r·c - i·s, r·s + i·c).
#[inline(always)]
pub(crate) fn rotate(r: Lanes, i: Lanes, c: Lanes, s: Lanes) -> (Lanes, Lanes) {
    (sub(mul(r, c), mul(i, s)), add(mul(r, s), mul(i, c)))
}

/// A slice's values four at a time; [`Fft::new`] makes every pass's runs a multiple of four.
#[inline(always)]
pub(crate) fn fours(v: &[f32]) -> &[Lanes] {
    v.as_chunks::<4>().0
}

#[inline(always)]
pub(crate) fn fours_mut(v: &mut [f32]) -> &mut [Lanes] {
    v.as_chunks_mut::<4>().0
}

#[inline(always)]
fn radix2(re: &mut [f32], im: &mut [f32], s: usize, w: &(Vec<f32>, Vec<f32>)) {
    let half = s / 2;
    let pairs = fours(&w.0).iter().zip(fours(&w.1));
    for (rb, ib) in re.chunks_exact_mut(s).zip(im.chunks_exact_mut(s)) {
        let (r0, r1) = rb.split_at_mut(half);
        let (i0, i1) = ib.split_at_mut(half);
        let a = fours_mut(r0).iter_mut().zip(fours_mut(i0));
        let b = fours_mut(r1).iter_mut().zip(fours_mut(i1));
        for (((a_re, a_im), (b_re, b_im)), (&c, &sn)) in a.zip(b).zip(pairs.clone()) {
            let (t_re, t_im) = rotate(*b_re, *b_im, c, sn);
            *b_re = sub(*a_re, t_re);
            *b_im = sub(*a_im, t_im);
            *a_re = add(*a_re, t_re);
            *a_im = add(*a_im, t_im);
        }
    }
}

/// Two stages at once on each block of `s`: its quarters x0 to x3 at each j take the stage of
/// size s/2 (twiddle w2 = e^(2πi 2j/s)), then the stage of size s (w1 = e^(2πi j/s) for the
/// first and third quarters, w1 times i for the second and fourth).
#[inline(always)]
fn radix4(
    re: &mut [f32],
    im: &mut [f32],
    s: usize,
    w1: &(Vec<f32>, Vec<f32>),
    w2: &(Vec<f32>, Vec<f32>),
) {
    let q = s / 4;
    let w = fours(&w1.0)
        .iter()
        .zip(fours(&w1.1))
        .zip(fours(&w2.0).iter().zip(fours(&w2.1)));
    for (rb, ib) in re.chunks_exact_mut(s).zip(im.chunks_exact_mut(s)) {
        let (r01, r23) = rb.split_at_mut(2 * q);
        let (r0, r1) = r01.split_at_mut(q);
        let (r2, r3) = r23.split_at_mut(q);
        let (i01, i23) = ib.split_at_mut(2 * q);
        let (i0, i1) = i01.split_at_mut(q);
        let (i2, i3) = i23.split_at_mut(q);
        let x0 = fours_mut(r0).iter_mut().zip(fours_mut(i0));
        let x1 = fours_mut(r1).iter_mut().zip(fours_mut(i1));
        let x2 = fours_mut(r2).iter_mut().zip(fours_mut(i2));
        let x3 = fours_mut(r3).iter_mut().zip(fours_mut(i3));
        for (((((r0, i0), (r1, i1)), (r2, i2)), (r3, i3)), ((&c1, &s1), (&c2, &s2))) in
            x0.zip(x1).zip(x2).zip(x3).zip(w.clone())
        {
            // Stage of s/2: (x0, x1) and (x2, x3) with w2.
            let (t1r, t1i) = rotate(*r1, *i1, c2, s2);
            let (t3r, t3i) = rotate(*r3, *i3, c2, s2);
            let (a0r, a0i, a1r, a1i) = (add(*r0, t1r), add(*i0, t1i), sub(*r0, t1r), sub(*i0, t1i));
            let (a2r, a2i, a3r, a3i) = (add(*r2, t3r), add(*i2, t3i), sub(*r2, t3r), sub(*i2, t3i));
            // Stage of s: (a0, a2) with w1, (a1, a3) with w1 times i.
            let (u2r, u2i) = rotate(a2r, a2i, c1, s1);
            let (u3r, u3i) = rotate(a3r, a3i, c1, s1);
            // Times i: (-u3i, u3r).
            (*r0, *i0, *r2, *i2) = (add(a0r, u2r), add(a0i, u2i), sub(a0r, u2r), sub(a0i, u2i));
            (*r1, *i1, *r3, *i3) = (sub(a1r, u3i), add(a1i, u3r), add(a1r, u3i), sub(a1i, u3r));
        }
    }
}
