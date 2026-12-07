//! The complex FFT the inverse MDCT runs on: unnormalized, in the inverse direction
//! e^(+2πi nk/L), on inputs already in bit-reversed order, L a power of two from 16 up. The
//! first two radix-2 stages, whose twiddles are 1 and i, run as one pass without multiplying;
//! the rest run two stages at a time where they can (radix 4), so the data is passed over half
//! as often.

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

fn radix2(re: &mut [f32], im: &mut [f32], s: usize, w: &(Vec<f32>, Vec<f32>)) {
    let half = s / 2;
    for (rb, ib) in re.chunks_exact_mut(s).zip(im.chunks_exact_mut(s)) {
        let (r0, r1) = rb.split_at_mut(half);
        let (i0, i1) = ib.split_at_mut(half);
        let pairs = w.0.iter().zip(&w.1);
        for ((((a_re, a_im), b_re), b_im), (&c, &sn)) in r0
            .iter_mut()
            .zip(i0.iter_mut())
            .zip(r1.iter_mut())
            .zip(i1.iter_mut())
            .zip(pairs)
        {
            let t_re = *b_re * c - *b_im * sn;
            let t_im = *b_re * sn + *b_im * c;
            *b_re = *a_re - t_re;
            *b_im = *a_im - t_im;
            *a_re += t_re;
            *a_im += t_im;
        }
    }
}

/// Two stages at once on each block of `s`: its quarters x0 to x3 at each j take the stage of
/// size s/2 (twiddle w2 = e^(2πi 2j/s)), then the stage of size s (w1 = e^(2πi j/s) for the
/// first and third quarters, w1 times i for the second and fourth).
fn radix4(
    re: &mut [f32],
    im: &mut [f32],
    s: usize,
    w1: &(Vec<f32>, Vec<f32>),
    w2: &(Vec<f32>, Vec<f32>),
) {
    let q = s / 4;
    for (rb, ib) in re.chunks_exact_mut(s).zip(im.chunks_exact_mut(s)) {
        let (r01, r23) = rb.split_at_mut(2 * q);
        let (r0, r1) = r01.split_at_mut(q);
        let (r2, r3) = r23.split_at_mut(q);
        let (i01, i23) = ib.split_at_mut(2 * q);
        let (i0, i1) = i01.split_at_mut(q);
        let (i2, i3) = i23.split_at_mut(q);
        let x0 = r0.iter_mut().zip(i0.iter_mut());
        let x1 = r1.iter_mut().zip(i1.iter_mut());
        let x2 = r2.iter_mut().zip(i2.iter_mut());
        let x3 = r3.iter_mut().zip(i3.iter_mut());
        let w = w1.0.iter().zip(&w1.1).zip(w2.0.iter().zip(&w2.1));
        for (((((r0, i0), (r1, i1)), (r2, i2)), (r3, i3)), ((&c1, &s1), (&c2, &s2))) in
            x0.zip(x1).zip(x2).zip(x3).zip(w)
        {
            // Stage of s/2: (x0, x1) and (x2, x3) with w2.
            let (t1r, t1i) = (*r1 * c2 - *i1 * s2, *r1 * s2 + *i1 * c2);
            let (t3r, t3i) = (*r3 * c2 - *i3 * s2, *r3 * s2 + *i3 * c2);
            let (a0r, a0i, a1r, a1i) = (*r0 + t1r, *i0 + t1i, *r0 - t1r, *i0 - t1i);
            let (a2r, a2i, a3r, a3i) = (*r2 + t3r, *i2 + t3i, *r2 - t3r, *i2 - t3i);
            // Stage of s: (a0, a2) with w1, (a1, a3) with w1 times i.
            let (u2r, u2i) = (a2r * c1 - a2i * s1, a2r * s1 + a2i * c1);
            let (u3r, u3i) = (a3r * c1 - a3i * s1, a3r * s1 + a3i * c1);
            // Times i: (-u3i, u3r).
            (*r0, *i0, *r2, *i2) = (a0r + u2r, a0i + u2i, a0r - u2r, a0i - u2i);
            (*r1, *i1, *r3, *i3) = (a1r - u3i, a1i + u3r, a1r + u3i, a1i - u3r);
        }
    }
}
