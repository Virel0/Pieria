//! The inverse modified discrete cosine transform Vorbis I (4.3.7) takes from Sporer,
//! Brandenburg and Edler: N/2 coefficients X give N samples
//!
//!   y(n) = sum over k of X(k) cos(pi/(N/2) (n + 1/2 + N/4) (k + 1/2)),
//!
//! with no scaling. It's worked out through a DCT-IV of N/2 points, unfolded into the N
//! samples, and the DCT-IV through a complex FFT of N/4 points between two rotations.

use std::f64::consts::PI;

use crate::fft::{Fft, Lanes, add, fours, fours_mut, rotate, sub};

/// The transform for one block size.
#[derive(Debug, Clone)]
pub struct Imdct {
    /// N, the block size.
    n: usize,
    /// The rotation before the FFT, e^(i pi j / M) for j below N/4, M = N/2: cosines, then
    /// sines.
    pre: (Vec<f32>, Vec<f32>),
    /// The rotation after it, e^(i pi (k + 1/4) / M).
    post: (Vec<f32>, Vec<f32>),
    /// The FFT of N/4 points.
    fft: Fft,
    /// Where each FFT input goes, by bit reversal.
    order: Vec<u32>,
}

/// What a transform works in, reused from block to block.
#[derive(Debug, Default, Clone)]
pub struct Work {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Imdct {
    /// The transform of block size `n`, a power of two from 64 up.
    pub fn new(n: usize) -> Self {
        let m = n / 2;
        let l = n / 4;
        let angle = |a: f64| (a.cos() as f32, a.sin() as f32);
        let pre = (0..l).map(|j| angle(PI * j as f64 / m as f64)).unzip();
        let post = (0..l)
            .map(|k| angle(PI * (k as f64 + 0.25) / m as f64))
            .unzip();
        let bits = l.trailing_zeros();
        let order = (0..l as u32)
            .map(|i| i.reverse_bits() >> (32 - bits))
            .collect();
        Self {
            n,
            pre,
            post,
            fft: Fft::new(l),
            order,
        }
    }

    /// Transforms the N/2 coefficients `input` into the N samples `output`: with AVX2 where the
    /// processor has it (`crate::simd`), the same bits either way.
    pub fn inverse(&self, input: &[f32], output: &mut [f32], work: &mut Work) {
        crate::simd::imdct(self, input, output, work);
    }

    /// [`Imdct::inverse`] inlined into its caller, with the FFT, so that a caller compiled for
    /// wider instructions compiles all of it for them: `crate::simd`'s twin.
    #[inline(always)]
    pub(crate) fn inverse_inlined(&self, input: &[f32], output: &mut [f32], work: &mut Work) {
        let l = self.n / 4;
        work.re.resize(l, 0.0);
        work.im.resize(l, 0.0);
        if input.len() >= self.n / 2 {
            self.rotate_into_fft(input, work);
        } else {
            let mut padded = input.to_vec();
            padded.resize(self.n / 2, 0.0);
            self.rotate_into_fft(&padded, work);
        }
        self.fft.run_after_first_two(&mut work.re, &mut work.im);
        // Rotate again: the DCT-IV's even outputs v(2k) are the real parts, its odd ones
        // v(M - 1 - 2k) the imaginary parts.
        let post = fours(&self.post.0).iter().zip(fours(&self.post.1));
        let values = fours_mut(&mut work.re)
            .iter_mut()
            .zip(fours_mut(&mut work.im));
        for ((re, im), (&c, &s)) in values.zip(post) {
            (*re, *im) = rotate(*re, *im, c, s);
        }
        unfold(&work.re, &work.im, output);
    }

    /// The first rotation, of (X(2j) - i X(M - 1 - 2j)), into the FFT's input in bit-reversed
    /// place, and the FFT's first two stages, `input` holding M values. A four-point group of
    /// the first stages, at places 4c to 4c + 3, takes the j = jc + 0, L/2, L/4 and 3L/4 where
    /// 4c is jc bit-reversed, jc below L/4; four jc in a row go side by side, so the rotation
    /// reads the input in order and only the groups' stores are scattered.
    #[inline(always)]
    fn rotate_into_fft(&self, input: &[f32], work: &mut Work) {
        let m = self.n / 2;
        let quarter = self.n / 16;
        let part = |p: usize| {
            let forward = input.get(2 * p * quarter..2 * (p + 1) * quarter);
            let backward = input.get(m - 2 * (p + 1) * quarter..m - 2 * p * quarter);
            let cos = self.pre.0.get(p * quarter..(p + 1) * quarter);
            let sin = self.pre.1.get(p * quarter..(p + 1) * quarter);
            let f = forward.unwrap_or_default().as_chunks::<8>().0.iter();
            let b = backward
                .unwrap_or_default()
                .as_rchunks::<8>()
                .1
                .iter()
                .rev();
            let c = fours(cos.unwrap_or_default()).iter();
            let s = fours(sin.unwrap_or_default()).iter();
            f.zip(b).zip(c.zip(s)).map(|((f, b), (&c, &s))| {
                let [f0, _, f2, _, f4, _, f6, _] = *f;
                let [_, b1, _, b3, _, b5, _, b7] = *b;
                rotate([f0, f2, f4, f6], [-b7, -b5, -b3, -b1], c, s)
            })
        };
        let places = self.order.as_chunks::<4>().0.iter();
        let parts = part(0).zip(part(2)).zip(part(1).zip(part(3)));
        // The group's places 0 to 3 take quarters 0, 2, 1 and 3 (two bits reversed).
        for (&places, (((r0, i0), (r1, i1)), ((r2, i2), (r3, i3)))) in places.zip(parts) {
            let (a0r, a0i, a1r, a1i) = (add(r0, r1), add(i0, i1), sub(r0, r1), sub(i0, i1));
            let (a2r, a2i, a3r, a3i) = (add(r2, r3), add(i2, i3), sub(r2, r3), sub(i2, i3));
            // a3 times i is (-a3i, a3r).
            let re = [add(a0r, a2r), sub(a1r, a3i), sub(a0r, a2r), add(a1r, a3i)];
            let im = [add(a0i, a2i), add(a1i, a3r), sub(a0i, a2i), sub(a1i, a3r)];
            for ((at, re), im) in places.into_iter().zip(transpose(re)).zip(transpose(im)) {
                let at = at as usize;
                if let Some(slot) = work.re.get_mut(at..).and_then(<[f32]>::first_chunk_mut) {
                    *slot = re;
                }
                if let Some(slot) = work.im.get_mut(at..).and_then(<[f32]>::first_chunk_mut) {
                    *slot = im;
                }
            }
        }
    }
}

/// Four rows of four as four columns.
#[inline(always)]
fn transpose([a, b, c, d]: [Lanes; 4]) -> [Lanes; 4] {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a, b);
    let ([c0, c1, c2, c3], [d0, d1, d2, d3]) = (c, d);
    [
        [a0, b0, c0, d0],
        [a1, b1, c1, d1],
        [a2, b2, c2, d2],
        [a3, b3, c3, d3],
    ]
}

/// Puts the DCT-IV's outputs, `even[k]` = v(2k) and `odd[k]` = v(M - 1 - 2k) for k below
/// L = M/2, into the block's N = 4L samples, each output twice: y(n) = v(n + L) for n < L,
/// -v(3L - 1 - n) for L <= n < 3L, and -v(n - 3L) after. Each quarter of the block, taken in
/// pairs of samples, reads one k counting up and another counting down.
#[inline(always)]
fn unfold(even: &[f32], odd: &[f32], output: &mut [f32]) {
    let l = even.len();
    let h = l / 2;
    let (low, high) = output.split_at_mut((2 * l).min(output.len()));
    let (first, second) = low.split_at_mut(l.min(low.len()));
    let (third, fourth) = high.split_at_mut(l.min(high.len()));
    let (e_low, e_high) = even.split_at(h);
    let (o_low, o_high) = odd.split_at(h.min(odd.len()));
    // Second and fourth quarters: k = j counting up, k = L - 1 - j counting down.
    let pairs = eights(second).zip(eights(fourth));
    for ((s, f), ((eu, ou), (ed, od))) in pairs.zip(up(e_low, o_low).zip(down(e_high, o_high))) {
        *s = interleave(neg(ou), neg(ed));
        *f = interleave(neg(eu), neg(od));
    }
    // First and third quarters: k = L/2 + j counting up, k = L/2 - 1 - j counting down.
    let pairs = eights(first).zip(eights(third));
    for ((f, t), ((eu, ou), (ed, od))) in pairs.zip(up(e_high, o_high).zip(down(e_low, o_low))) {
        *f = interleave(eu, od);
        *t = interleave(neg(ou), neg(ed));
    }
}

/// Four k at a time counting up: `even` and `odd` four by four.
#[inline(always)]
fn up<'a>(even: &'a [f32], odd: &'a [f32]) -> impl Iterator<Item = (Lanes, Lanes)> + 'a {
    fours(even).iter().copied().zip(fours(odd).iter().copied())
}

/// Four k at a time counting down from the end, each four in descending order.
#[inline(always)]
fn down<'a>(even: &'a [f32], odd: &'a [f32]) -> impl Iterator<Item = (Lanes, Lanes)> + 'a {
    let e = even.as_rchunks::<4>().1.iter().rev();
    let o = odd.as_rchunks::<4>().1.iter().rev();
    e.map(|&v| reversed(v)).zip(o.map(|&v| reversed(v)))
}

/// `v` eight values at a time.
#[inline(always)]
fn eights(v: &mut [f32]) -> std::slice::IterMut<'_, [f32; 8]> {
    v.as_chunks_mut::<8>().0.iter_mut()
}

#[inline(always)]
fn neg(v: Lanes) -> Lanes {
    v.map(|x| -x)
}

#[inline(always)]
fn reversed([a, b, c, d]: Lanes) -> Lanes {
    [d, c, b, a]
}

#[inline(always)]
fn interleave([a0, a1, a2, a3]: Lanes, [b0, b1, b2, b3]: Lanes) -> [f32; 8] {
    [a0, b0, a1, b1, a2, b2, a3, b3]
}

#[cfg(test)]
mod tests;
