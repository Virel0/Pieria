//! CELT's inverse MDCT with its low-overlap window (RFC 6716, 4.3.7): a quarter-size complex
//! FFT between a pre- and a post-rotation, then the window's mirrored halves added in.
//! [`Mdct::backward_with`] fuses each product added to something with `FMA` (`crate::simd`).

use super::OVERLAP;
use super::fft::{self, Plan, plan};
use crate::simd::madd;

/// The longest transform: 1920 inputs for 960 outputs.
const N_MAX: usize = 1920;

/// The inverse transforms of every frame size, and CELT's window.
#[derive(Debug, Clone)]
pub(super) struct Mdct {
    /// For each transform size, the pre- and post-rotation's cosines: cos(2 pi i / n) and
    /// cos(2 pi (n / 4 - i) / n) for i up to n / 4.
    rotations: [(Vec<f32>, Vec<f32>); 4],
    /// The same for the pre-rotation, in the order the FFT reads its inputs.
    pre: [(Vec<f32>, Vec<f32>); 4],
    /// The FFT of each size: 480 points shifted right by the index.
    plans: [Plan; 4],
    /// The window's rising half.
    pub window: [f32; OVERLAP],
    /// The FFT's input, in the order it reads it, and its output, real and imaginary parts
    /// apart.
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    g: Vec<f32>,
}

impl Mdct {
    pub(super) fn new() -> Self {
        let n4 = N_MAX / 4;
        let rotations: [(Vec<f32>, Vec<f32>); 4] = [0, 1, 2, 3].map(|shift| {
            let n = N_MAX >> shift;
            let cos = |i: usize| (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos() as f32;
            (
                (0..n / 4).map(cos).collect(),
                (0..n / 4).map(|i| cos(n / 4 - i)).collect(),
            )
        });
        let plans = [plan(n4), plan(n4 / 2), plan(n4 / 4), plan(n4 / 8)];
        let pre = [0, 1, 2, 3].map(|shift| {
            let (t0, t1) = rotations
                .get(shift)
                .map_or((&[][..], &[][..]), |(a, b)| (a.as_slice(), b.as_slice()));
            let inputs = plans.get(shift).map_or(&[][..], Plan::inputs);
            let at = |t: &[f32], i: usize| t.get(i).copied().unwrap_or(0.0);
            let t0 = inputs.iter().map(|&i| at(t0, i)).collect();
            let t1 = inputs.iter().map(|&i| at(t1, i)).collect();
            (t0, t1)
        });
        let window = celt_window();
        Self {
            rotations,
            pre,
            plans,
            window,
            input: [0, 1].map(|_| vec![0.0; fft::scratch_len(n4)]),
            output: [0, 1].map(|_| vec![0.0; fft::scratch_len(n4)]),
            g: vec![0.0; N_MAX / 2],
        }
    }

    /// The inverse MDCT of the `n / 2` coefficients `input[0], input[stride], ...`, where
    /// `n = 1920 >> shift`, windowed and added into `out` (`clt_mdct_backward`): `out` holds
    /// the transform's middle `n / 2 + OVERLAP` samples, starting `OVERLAP` before the middle
    /// half; its first `OVERLAP` samples are added to, the rest are written. Fused with `FMA`,
    /// and inlined into its caller, so that a caller compiled for FMA compiles it for FMA too.
    #[inline(always)]
    pub(crate) fn backward_with<const FMA: bool>(
        &mut self,
        input: &[f32],
        out: &mut [f32],
        shift: usize,
        stride: usize,
    ) {
        let n = N_MAX >> shift;
        let (n2, n4) = (n >> 1, n >> 2);
        let sine = 2.0 * std::f32::consts::PI * 0.125 / n as f32;
        let Some((t0, t1)) = self.rotations.get(shift) else {
            return;
        };
        let Some(plan) = self.plans.get(shift) else {
            return;
        };
        // The pre-rotation: the even inputs from the start, the odd ones from the end
        // backwards, each put where the FFT reads it.
        let [in_re, in_im] = &mut self.input;
        let [out_re, out_im] = &mut self.output;
        gather(input, stride, n2, plan.inputs(), (out_re, out_im));
        let Some((p0, p1)) = self.pre.get(shift) else {
            return;
        };
        let rows = in_re
            .iter_mut()
            .zip(in_im.iter_mut())
            .zip(p0.iter().zip(p1));
        for (((re, im), (&c0, &c1)), (&x1, &x2)) in rows.zip(out_re.iter().zip(out_im.iter())) {
            let yr = madd::<FMA>(x1, c1, -x2 * c0);
            let yi = madd::<FMA>(-x2, c1, -(x1 * c0));
            *re = madd::<FMA>(-yi, sine, yr);
            *im = madd::<FMA>(yr, sine, yi);
        }
        fft::inverse_with::<FMA>(plan, (in_re, in_im), (out_re, out_im));
        let rows = out_re
            .iter_mut()
            .zip(out_im.iter_mut())
            .zip(t0.iter().zip(t1))
            .take(n4);
        for ((re, im), (&c0, &c1)) in rows {
            let yr = madd::<FMA>(*re, c0, -(*im * c1));
            let yi = madd::<FMA>(*im, c0, *re * c1);
            *re = madd::<FMA>(-yi, sine, yr);
            *im = madd::<FMA>(yr, sine, yi);
        }
        // The real values of the transform, in order: the even ones from the first half of
        // the FFT's output, the odd ones from its second half backwards.
        let g = self.g.get_mut(..n2).unwrap_or_default();
        let pairs = g
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(out_re.iter())
            .zip(out_im.get(..n4).unwrap_or_default().iter().rev());
        for (([even, odd], &a), &b) in pairs {
            *even = -a;
            *odd = b;
        }
        window::<FMA>(g, out, &self.window, n2);
    }
}

/// CELT's window's rising half: sin(pi/2 sin^2(pi/2 (i + 1/2) / OVERLAP)) (4.3.7).
pub(super) fn celt_window() -> [f32; OVERLAP] {
    let mut window = [0f32; OVERLAP];
    for (i, w) in window.iter_mut().enumerate() {
        let half_pi = 0.5 * std::f64::consts::PI;
        let s = (half_pi * (i as f64 + 0.5) / OVERLAP as f64).sin();
        *w = (half_pi * s * s).sin() as f32;
    }
    window
}

/// The inputs of the pre-rotation in the order the FFT reads them, place `p` of `x` from
/// pre-rotation `i = inputs[p]`: the even coefficient `input[2 i stride]` from the start, and
/// the odd one `input[(n2 - 1 - 2 i) stride]` from the end backwards. A place no input fills
/// gets zeros.
#[inline(always)]
fn gather(input: &[f32], stride: usize, n2: usize, inputs: &[usize], x: (&mut [f32], &mut [f32])) {
    let at = |i: usize| input.get(i * stride).copied().unwrap_or(0.0);
    for ((x1, x2), &i) in x.0.iter_mut().zip(x.1.iter_mut()).zip(inputs) {
        let Some(odd) = n2.checked_sub(1 + 2 * i) else {
            (*x1, *x2) = (0.0, 0.0);
            continue;
        };
        *x1 = at(2 * i);
        *x2 = at(odd);
    }
}

/// Puts the transform's values `g` into `out` shifted by half the overlap, the window's rising
/// half folded into the start (added to what the transform before left) and its falling half
/// into the end.
#[inline(always)]
fn window<const FMA: bool>(g: &[f32], out: &mut [f32], window: &[f32; OVERLAP], n2: usize) {
    let half = OVERLAP / 2;
    let (head, rest) = out.split_at_mut(OVERLAP.min(out.len()));
    let (middle, tail) = rest.split_at_mut((n2 - OVERLAP).min(rest.len()));
    let (rise, fall) = window.split_at(half);
    let (head_lo, head_hi) = head.split_at_mut(half.min(head.len()));
    let g_head = g.get(..half).unwrap_or_default().iter().rev();
    let heads = head_lo.iter_mut().zip(head_hi.iter_mut().rev()).zip(g_head);
    for (((lo, hi), &a), (&w0, &w1)) in heads.zip(rise.iter().zip(fall.iter().rev())) {
        *lo = madd::<FMA>(-w0, a, *lo);
        *hi = madd::<FMA>(w1, a, *hi);
    }
    middle.copy_from_slice(g.get(half..n2 - half).unwrap_or_default());
    let (tail_lo, tail_hi) = tail.split_at_mut(half.min(tail.len()));
    let g_tail = g.get(n2 - half..).unwrap_or_default().iter();
    let tails = tail_lo
        .iter_mut()
        .zip(tail_hi.get_mut(..half).unwrap_or_default().iter_mut().rev())
        .zip(g_tail);
    for (((lo, hi), &b), (&w0, &w1)) in tails.zip(rise.iter().zip(fall.iter().rev())) {
        *hi = w0 * b;
        *lo = w1 * b;
    }
}

#[cfg(test)]
mod tests;
