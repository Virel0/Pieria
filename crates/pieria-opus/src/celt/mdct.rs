//! CELT's inverse MDCT with its low-overlap window (RFC 6716, 4.3.7): a quarter-size complex
//! FFT between a pre- and a post-rotation, then the window's mirrored halves added in.

use super::OVERLAP;

/// The longest transform: 1920 inputs for 960 outputs.
const N_MAX: usize = 1920;

/// A complex number.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Complex {
    re: f32,
    im: f32,
}

impl Complex {
    fn mul(self, o: Self) -> Self {
        Self {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }

    fn add(self, o: Self) -> Self {
        Self {
            re: self.re + o.re,
            im: self.im + o.im,
        }
    }
}

/// The inverse transforms of every frame size, and CELT's window.
#[derive(Debug, Clone)]
pub(super) struct Mdct {
    /// For each transform size, the pre- and post-rotation's cosines: cos(2 pi i / n) and
    /// cos(2 pi (n / 4 - i) / n) for i up to n / 4.
    rotations: [Vec<(f32, f32)>; 4],
    /// The FFT of each size: 480 points shifted right by the index.
    plans: [Plan; 4],
    /// The window's rising half.
    pub window: [f32; OVERLAP],
    f: Vec<Complex>,
    f2: Vec<Complex>,
    g: Vec<f32>,
}

impl Mdct {
    pub(super) fn new() -> Self {
        let n4 = N_MAX / 4;
        let rotations = [0, 1, 2, 3].map(|shift| {
            let n = N_MAX >> shift;
            let cos = |i: usize| (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos() as f32;
            (0..n / 4).map(|i| (cos(i), cos(n / 4 - i))).collect()
        });
        let mut window = [0f32; OVERLAP];
        for (i, w) in window.iter_mut().enumerate() {
            let half_pi = 0.5 * std::f64::consts::PI;
            let s = (half_pi * (i as f64 + 0.5) / OVERLAP as f64).sin();
            *w = (half_pi * s * s).sin() as f32;
        }
        Self {
            rotations,
            plans: [plan(n4), plan(n4 / 2), plan(n4 / 4), plan(n4 / 8)],
            window,
            f: vec![Complex::default(); n4],
            f2: vec![Complex::default(); n4],
            g: vec![0.0; N_MAX / 2],
        }
    }

    /// The inverse MDCT of the `n / 2` coefficients `input[0], input[stride], ...`, where
    /// `n = 1920 >> shift`, windowed and added into `out` (`clt_mdct_backward`): `out` holds
    /// the transform's middle `n / 2 + OVERLAP` samples, starting `OVERLAP` before the middle
    /// half; its first `OVERLAP` samples are added to, the rest are written.
    pub(super) fn backward(&mut self, input: &[f32], out: &mut [f32], shift: usize, stride: usize) {
        let n = N_MAX >> shift;
        let (n2, n4) = (n >> 1, n >> 2);
        let half = OVERLAP / 2;
        let sine = 2.0 * std::f32::consts::PI * 0.125 / n as f32;
        let rot = self.rotations.get(shift).map_or(&[][..], Vec::as_slice);
        let ends = input
            .get(..(stride * (n2 - 1) + 1).min(input.len()))
            .unwrap_or_default();
        let firsts = ends.iter().step_by(2 * stride);
        let lasts = ends.iter().rev().step_by(2 * stride);
        for (((f, &(t0, t1)), &x1), &x2) in self.f2.iter_mut().zip(rot).zip(firsts).zip(lasts) {
            let yr = -x2 * t0 + x1 * t1;
            let yi = -x2 * t1 - x1 * t0;
            *f = Complex {
                re: yr - yi * sine,
                im: yi + yr * sine,
            };
        }
        ifft(&self.plans, &mut self.f, &self.f2, n4, shift);
        let f = self.f.get_mut(..n4).unwrap_or_default();
        for (f, &(t0, t1)) in f.iter_mut().zip(rot) {
            let yr = f.re * t0 - f.im * t1;
            let yi = f.im * t0 + f.re * t1;
            *f = Complex {
                re: yr - yi * sine,
                im: yi + yr * sine,
            };
        }
        // The real values of the transform, in order: the even ones from the first half of
        // the FFT's output, the odd ones from its second half backwards.
        let g = self.g.get_mut(..n2).unwrap_or_default();
        let pairs = g
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(f.iter())
            .zip(f.iter().rev());
        for (([even, odd], a), b) in pairs {
            *even = -a.re;
            *odd = b.im;
        }
        // The output is the values shifted by half the overlap, the window's rising half
        // folded into the start (added to what the transform before left) and its falling
        // half into the end.
        let (head, rest) = out.split_at_mut(OVERLAP.min(out.len()));
        let (middle, tail) = rest.split_at_mut((n2 - OVERLAP).min(rest.len()));
        let (rise, fall) = self.window.split_at(half);
        let (head_lo, head_hi) = head.split_at_mut(half.min(head.len()));
        let g_head = g.get(..half).unwrap_or_default().iter().rev();
        let heads = head_lo.iter_mut().zip(head_hi.iter_mut().rev()).zip(g_head);
        for (((lo, hi), &a), (&w0, &w1)) in heads.zip(rise.iter().zip(fall.iter().rev())) {
            *lo += -w0 * a;
            *hi += w1 * a;
        }
        middle.copy_from_slice(g.get(half..n2 - half).unwrap_or_default());
        let (tail_lo, tail_hi) = tail.split_at_mut(half.min(tail.len()));
        let g_tail = g.get(n2 - half..).unwrap_or_default().iter();
        let tails = tail_lo
            .iter_mut()
            .zip(tail_hi.iter_mut().take(half).rev())
            .zip(g_tail);
        for (((lo, hi), &b), (&w0, &w1)) in tails.zip(rise.iter().zip(fall.iter().rev())) {
            *hi = w0 * b;
            *lo = w1 * b;
        }
    }
}

/// The unscaled inverse FFT of the first `n` values of `input` into `out`, where `n` is 480
/// shifted right by `shift`: the last stage's small transforms straight from the input, in the
/// order the stages before join them, then each stage before in turn, across the whole output.
fn ifft(plans: &[Plan; 4], out: &mut [Complex], input: &[Complex], n: usize, shift: usize) {
    let (Some(plan), Some(out), Some(input)) = (plans.get(shift), out.get_mut(..n), input.get(..n))
    else {
        return;
    };
    let Some((last, rest)) = plan.stages.split_last() else {
        return;
    };
    let p = last.radix;
    let stride = n / p;
    for (chunk, &at) in out.chunks_exact_mut(p).zip(&plan.leaves) {
        let from = input.get(at..).unwrap_or_default();
        for (o, x) in chunk.iter_mut().zip(from.iter().step_by(stride)) {
            *o = *x;
        }
    }
    butterflies(out, last);
    for stage in rest.iter().rev() {
        butterflies(out, stage);
    }
}

/// Every butterfly of `stage` across `out`.
fn butterflies(out: &mut [Complex], stage: &Stage) {
    let (p, m) = (stage.radix, stage.m);
    for chunk in out.chunks_exact_mut(p * m) {
        match p {
            2 => radix2(chunk, m, &stage.twiddles),
            3 => radix3(chunk, m, &stage.twiddles),
            4 => radix4(chunk, m, &stage.twiddles),
            _ => radix5(chunk, m, &stage.twiddles),
        }
    }
}

/// An FFT's stages, first to last, and where in the input each of the last stage's small
/// transforms starts.
#[derive(Debug, Clone)]
struct Plan {
    stages: Vec<Stage>,
    leaves: Vec<usize>,
}

/// One stage of an FFT: its radix, the length of each sub-transform it joins, and for each
/// position in them the twiddles of the inputs after the first.
#[derive(Debug, Clone)]
struct Stage {
    radix: usize,
    m: usize,
    twiddles: Vec<Complex>,
}

/// The stages of the inverse FFT of `n` points, `n` being 60 times a power of two up to 480.
fn plan(n: usize) -> Plan {
    let mut factors = Vec::new();
    let mut rest = n;
    for p in [4, 2, 3, 5] {
        while rest.is_multiple_of(p) && (p != 2 || !rest.is_multiple_of(4)) {
            factors.push(p);
            rest /= p;
        }
    }
    let mut stride = 1;
    let mut stages = Vec::new();
    for &p in &factors {
        let m = n / (stride * p);
        let mut twiddles = Vec::with_capacity(m * (p - 1));
        for k in 0..m {
            for q in 1..p {
                let phase = 2.0 * std::f64::consts::PI * (q * k * stride) as f64 / n as f64;
                twiddles.push(Complex {
                    re: phase.cos() as f32,
                    im: phase.sin() as f32,
                });
            }
        }
        stages.push(Stage {
            radix: p,
            m,
            twiddles,
        });
        stride *= p;
    }
    // Leaf g's input starts at the sum of each stage's digit of g times the stride of the
    // input at that stage: the first stage's radix is the most significant digit.
    let last = factors.last().copied().unwrap_or(1);
    let leaves = (0..n / last)
        .map(|g| {
            let (mut at, mut stride, mut rest, mut size) = (0, 1, g, n / last);
            for &p in factors.iter().take(factors.len().saturating_sub(1)) {
                size /= p;
                at += (rest / size) * stride;
                rest %= size;
                stride *= p;
            }
            at
        })
        .collect();
    Plan { stages, leaves }
}

/// `i` times `z`.
fn times_i(z: Complex) -> Complex {
    Complex {
        re: -z.im,
        im: z.re,
    }
}

fn sub(a: Complex, b: Complex) -> Complex {
    Complex {
        re: a.re - b.re,
        im: a.im - b.im,
    }
}

fn scale(a: Complex, s: f32) -> Complex {
    Complex {
        re: a.re * s,
        im: a.im * s,
    }
}

fn radix2(out: &mut [Complex], m: usize, twiddles: &[Complex]) {
    let (a, b) = out.split_at_mut(m);
    for ((x0, x1), t) in a.iter_mut().zip(b.iter_mut()).zip(twiddles) {
        let a1 = x1.mul(*t);
        let a0 = *x0;
        *x0 = a0.add(a1);
        *x1 = sub(a0, a1);
    }
}

fn radix3(out: &mut [Complex], m: usize, twiddles: &[Complex]) {
    let half_sqrt3 = (0.75f64).sqrt() as f32;
    let (a, rest) = out.split_at_mut(m);
    let (b, c) = rest.split_at_mut(m);
    for (((x0, x1), x2), t) in a
        .iter_mut()
        .zip(b.iter_mut())
        .zip(c.iter_mut())
        .zip(twiddles.as_chunks::<2>().0)
    {
        let [t1, t2] = t;
        let (a0, a1, a2) = (*x0, x1.mul(*t1), x2.mul(*t2));
        let sum = a1.add(a2);
        let diff = times_i(scale(sub(a1, a2), half_sqrt3));
        let mid = sub(a0, scale(sum, 0.5));
        *x0 = a0.add(sum);
        *x1 = mid.add(diff);
        *x2 = sub(mid, diff);
    }
}

fn radix4(out: &mut [Complex], m: usize, twiddles: &[Complex]) {
    let (a, rest) = out.split_at_mut(m);
    let (b, rest) = rest.split_at_mut(m);
    let (c, d) = rest.split_at_mut(m);
    let rows = a
        .iter_mut()
        .zip(b.iter_mut())
        .zip(c.iter_mut())
        .zip(d.iter_mut());
    for ((((x0, x1), x2), x3), t) in rows.zip(twiddles.as_chunks::<3>().0) {
        let &[t1, t2, t3] = t;
        let (a0, a1, a2, a3) = (*x0, x1.mul(t1), x2.mul(t2), x3.mul(t3));
        let (s0, s1) = (a0.add(a2), sub(a0, a2));
        let (s2, s3) = (a1.add(a3), times_i(sub(a1, a3)));
        *x0 = s0.add(s2);
        *x2 = sub(s0, s2);
        *x1 = s1.add(s3);
        *x3 = sub(s1, s3);
    }
}

fn radix5(out: &mut [Complex], m: usize, twiddles: &[Complex]) {
    let tau = 2.0 * std::f64::consts::PI / 5.0;
    let (c1, s1) = (tau.cos() as f32, tau.sin() as f32);
    let (c2, s2) = ((2.0 * tau).cos() as f32, (2.0 * tau).sin() as f32);
    let (a, rest) = out.split_at_mut(m);
    let (b, rest) = rest.split_at_mut(m);
    let (c, rest) = rest.split_at_mut(m);
    let (d, e) = rest.split_at_mut(m);
    let rows = a
        .iter_mut()
        .zip(b.iter_mut())
        .zip(c.iter_mut())
        .zip(d.iter_mut())
        .zip(e.iter_mut());
    for (((((x0, x1), x2), x3), x4), t) in rows.zip(twiddles.as_chunks::<4>().0) {
        let &[t1, t2, t3, t4] = t;
        let a0 = *x0;
        let (a1, a2, a3, a4) = (x1.mul(t1), x2.mul(t2), x3.mul(t3), x4.mul(t4));
        let (sum1, diff1) = (a1.add(a4), sub(a1, a4));
        let (sum2, diff2) = (a2.add(a3), sub(a2, a3));
        let r1 = a0.add(scale(sum1, c1)).add(scale(sum2, c2));
        let i1 = times_i(scale(diff1, s1).add(scale(diff2, s2)));
        let r2 = a0.add(scale(sum1, c2)).add(scale(sum2, c1));
        let i2 = times_i(sub(scale(diff1, s2), scale(diff2, s1)));
        *x0 = a0.add(sum1).add(sum2);
        *x1 = r1.add(i1);
        *x4 = sub(r1, i1);
        *x2 = r2.add(i2);
        *x3 = sub(r2, i2);
    }
}

#[cfg(test)]
mod tests;
