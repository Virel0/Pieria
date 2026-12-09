//! A complex inverse FFT of a power-of-two size, for the IMDCT (ETSI TS 102 366, 6.9.4):
//! `z[n] = Σ Z[k]·e^(2πikn/N)`, unscaled. Radix-4 stages, the first of them without twiddles,
//! then one radix-2 stage when the size is an odd power of two, in place on input given in
//! bit-reversed order, with the real and imaginary parts in separate arrays so the butterflies
//! of a stage run over plain slices.

/// One stage's twiddle factors for each butterfly position `j`: `W^j`, `W^2j` and `W^3j`, with
/// `W = e^(2πi/4L)` for a stage that joins four transforms of `L` points.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Twiddle {
    pub(crate) r1: f32,
    pub(crate) i1: f32,
    pub(crate) r2: f32,
    pub(crate) i2: f32,
    pub(crate) r3: f32,
    pub(crate) i3: f32,
}

/// The tables for one size.
#[derive(Debug, Clone)]
pub(crate) struct Fft {
    /// Where input `k` goes: `k` with its bits reversed.
    order: Vec<u16>,
    /// Each radix-4 stage's `L` and twiddles, smallest first, after the first, whose `L` is 1.
    stages: Vec<(usize, Vec<Twiddle>)>,
    /// The last stage's twiddles `e^(2πij/N)` when it is radix-2.
    last: Vec<(f32, f32)>,
}

impl Fft {
    /// The tables for `n` points; `n` is a power of two from 4 to 2^15.
    pub(crate) fn new(n: usize) -> Self {
        let bits = n.trailing_zeros();
        let order = (0..n)
            .map(|k| (k.reverse_bits() >> (usize::BITS - bits)) as u16)
            .collect();
        let mut stages = Vec::new();
        let mut span = 4;
        while span * 4 <= n {
            let step = std::f64::consts::TAU / (4 * span) as f64;
            let twiddles = (0..span)
                .map(|j| {
                    let w = |m: usize| {
                        let angle = step * (m * j) as f64;
                        (angle.cos() as f32, angle.sin() as f32)
                    };
                    let ((r1, i1), (r2, i2), (r3, i3)) = (w(1), w(2), w(3));
                    Twiddle {
                        r1,
                        i1,
                        r2,
                        i2,
                        r3,
                        i3,
                    }
                })
                .collect();
            stages.push((span, twiddles));
            span *= 4;
        }
        let last = if bits % 2 == 1 {
            (0..n / 2)
                .map(|j| {
                    let angle = std::f64::consts::TAU * j as f64 / n as f64;
                    (angle.cos() as f32, angle.sin() as f32)
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            order,
            stages,
            last,
        }
    }

    /// Where input `k` is to be put before [`Fft::run`].
    #[inline]
    pub(crate) fn place(&self, k: usize) -> usize {
        usize::from(self.order.get(k).copied().unwrap_or(0))
    }

    /// The twiddles of the radix-4 stage joining transforms of `span` points, if there is one.
    pub(crate) fn stage(&self, span: usize) -> &[Twiddle] {
        let stage = self.stages.iter().find(|(s, _)| *s == span);
        stage.map_or(&[], |(_, twiddles)| twiddles.as_slice())
    }

    /// The last stage's twiddles where it is radix-2, else none.
    pub(crate) fn last(&self) -> &[(f32, f32)] {
        &self.last
    }

    /// Transforms `re` and `im`, which hold the input in the order [`Fft::place`] gives, into
    /// the output in natural order. Both have the size the tables were made for.
    pub(crate) fn run(&self, re: &mut [f32], im: &mut [f32]) {
        self.run_inlined(re, im);
    }

    /// [`Fft::run`], inlined into its caller, so a caller compiled for wider instructions
    /// (`crate::simd`) runs it with them.
    #[inline(always)]
    pub(crate) fn run_inlined(&self, re: &mut [f32], im: &mut [f32]) {
        let quads = re.as_chunks_mut::<4>().0.iter_mut();
        for (r, i) in quads.zip(im.as_chunks_mut::<4>().0.iter_mut()) {
            first_radix4(r, i);
        }
        for (span, twiddles) in &self.stages {
            // The sizes the IMDCT uses go through groups of fixed size, which the compiler
            // unrolls and vectorises.
            match *span {
                4 => stage::<16, 4>(re, im, twiddles),
                16 => stage::<64, 16>(re, im, twiddles),
                _ => {
                    let groups = re
                        .chunks_exact_mut(4 * span)
                        .zip(im.chunks_exact_mut(4 * span));
                    for (gr, gi) in groups {
                        radix4(quarters(gr, *span), quarters(gi, *span), twiddles);
                    }
                }
            }
        }
        if !self.last.is_empty() {
            let half = re.len() / 2;
            let (r0, r1) = re.split_at_mut(half);
            let (i0, i1) = im.split_at_mut(half);
            match (
                (r0.first_chunk_mut::<64>(), r1.first_chunk_mut::<64>()),
                (i0.first_chunk_mut::<64>(), i1.first_chunk_mut::<64>()),
                self.last.first_chunk::<64>(),
            ) {
                ((Some(r0), Some(r1)), (Some(i0), Some(i1)), Some(w)) if half == 64 => {
                    radix2(r0, r1, i0, i1, w);
                }
                _ => radix2(r0, r1, i0, i1, &self.last),
            }
        }
    }
}

/// The last stage, radix-2, joining two transforms of `L` points with twiddles `w`.
#[cfg_attr(target_arch = "x86_64", inline(always))]
#[cfg_attr(not(target_arch = "x86_64"), inline)]
fn radix2(r0: &mut [f32], r1: &mut [f32], i0: &mut [f32], i1: &mut [f32], w: &[(f32, f32)]) {
    let pairs = r0
        .iter_mut()
        .zip(i0.iter_mut())
        .zip(r1.iter_mut().zip(i1.iter_mut()));
    for (((r0, i0), (r1, i1)), &(c, s)) in pairs.zip(w) {
        let (br, bi) = (*r1 * c - *i1 * s, *r1 * s + *i1 * c);
        (*r1, *i1) = (*r0 - br, *i0 - bi);
        (*r0, *i0) = (*r0 + br, *i0 + bi);
    }
}

/// The first radix-4 stage, of four-point transforms, whose twiddles are all 1. In
/// bit-reversed order the inputs are samples 0, 2, 1 and 3 modulo 4.
#[cfg_attr(target_arch = "x86_64", inline(always))]
#[cfg_attr(not(target_arch = "x86_64"), inline)]
fn first_radix4(r: &mut [f32; 4], i: &mut [f32; 4]) {
    let (t0r, t0i) = (r[0] + r[1], i[0] + i[1]);
    let (t1r, t1i) = (r[0] - r[1], i[0] - i[1]);
    let (t2r, t2i) = (r[2] + r[3], i[2] + i[3]);
    let (t3r, t3i) = (r[2] - r[3], i[2] - i[3]);
    *r = [t0r + t2r, t1r - t3i, t0r - t2r, t1r + t3i];
    *i = [t0i + t2i, t1i + t3r, t0i - t2i, t1i - t3r];
}

/// A radix-4 stage joining transforms of `L` points in groups of `G` = 4·`L`.
#[cfg_attr(target_arch = "x86_64", inline(always))]
#[cfg_attr(not(target_arch = "x86_64"), inline)]
fn stage<const G: usize, const L: usize>(re: &mut [f32], im: &mut [f32], twiddles: &[Twiddle]) {
    let Some(w) = twiddles.first_chunk::<L>() else {
        return;
    };
    let groups = re
        .as_chunks_mut::<G>()
        .0
        .iter_mut()
        .zip(im.as_chunks_mut::<G>().0);
    for (gr, gi) in groups {
        radix4(quarters(gr, L), quarters(gi, L), w);
    }
}

/// `data` cut into four parts of `span`.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn quarters(data: &mut [f32], span: usize) -> [&mut [f32]; 4] {
    let (a, rest) = data.split_at_mut(span);
    let (b, rest) = rest.split_at_mut(span);
    let (c, d) = rest.split_at_mut(span);
    [a, b, c, d]
}

/// Joins four transforms of `L` points into one of `4L`. In bit-reversed order the quarters hold
/// the transforms of the input's samples whose index is 0, 2, 1 and 3 modulo 4.
#[cfg_attr(target_arch = "x86_64", inline(always))]
#[cfg_attr(not(target_arch = "x86_64"), inline)]
fn radix4(re: [&mut [f32]; 4], im: [&mut [f32]; 4], twiddles: &[Twiddle]) {
    let [r0, r1, r2, r3] = re;
    let [i0, i1, i2, i3] = im;
    let reals = r0
        .iter_mut()
        .zip(r1.iter_mut())
        .zip(r2.iter_mut())
        .zip(r3.iter_mut());
    let imags = i0
        .iter_mut()
        .zip(i1.iter_mut())
        .zip(i2.iter_mut())
        .zip(i3.iter_mut());
    for ((((r0, r1), r2), r3), ((((i0, i1), i2), i3), w)) in reals.zip(imags.zip(twiddles)) {
        // a1 from the quarter of residue 1 (the third), a2 from residue 2 (the second).
        let (a0r, a0i) = (*r0, *i0);
        let (a1r, a1i) = (*r2 * w.r1 - *i2 * w.i1, *r2 * w.i1 + *i2 * w.r1);
        let (a2r, a2i) = (*r1 * w.r2 - *i1 * w.i2, *r1 * w.i2 + *i1 * w.r2);
        let (a3r, a3i) = (*r3 * w.r3 - *i3 * w.i3, *r3 * w.i3 + *i3 * w.r3);
        let (t0r, t0i) = (a0r + a2r, a0i + a2i);
        let (t1r, t1i) = (a0r - a2r, a0i - a2i);
        let (t2r, t2i) = (a1r + a3r, a1i + a3i);
        let (t3r, t3i) = (a1r - a3r, a1i - a3i);
        // The inverse transform's fourth root of unity is i: i·t3 = (−t3i, t3r).
        (*r0, *i0) = (t0r + t2r, t0i + t2i);
        (*r2, *i2) = (t0r - t2r, t0i - t2i);
        (*r1, *i1) = (t1r - t3i, t1i + t3r);
        (*r3, *i3) = (t1r + t3i, t1i - t3r);
    }
}

#[cfg(test)]
mod tests;
