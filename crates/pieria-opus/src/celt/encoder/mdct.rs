//! CELT's forward MDCT with its low-overlap window, the reference's `clt_mdct_forward`: the
//! input windowed and folded into a quarter-size complex sequence, rotated, transformed by an
//! FFT and rotated back. The FFT is the decoder's inverse one run on swapped real and
//! imaginary parts, which gives the forward transform.

use crate::celt::OVERLAP;
use crate::celt::fft::{self, Plan, plan};
use crate::celt::mdct::celt_window;

/// The longest transform: 1920 inputs for 960 outputs.
const N_MAX: usize = 1920;

/// The forward transforms of every frame size, with their tables and buffers.
#[derive(Debug, Clone)]
pub(super) struct Forward {
    /// For each size, cos(2 pi i / n) and cos(2 pi (n / 4 - i) / n) for i up to n / 4.
    rotations: [(Vec<f32>, Vec<f32>); 4],
    plans: [Plan; 4],
    /// CELT's window's rising half.
    pub window: [f32; OVERLAP],
    /// The folded sequence, then the FFT's input in the order it reads it, and its output.
    folded: [Vec<f32>; 2],
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
}

impl Forward {
    pub(super) fn new() -> Self {
        let n4 = N_MAX / 4;
        let rotations = [0, 1, 2, 3].map(|shift| {
            let n = N_MAX >> shift;
            let cos = |i: usize| (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos() as f32;
            (
                (0..n / 4).map(cos).collect(),
                (0..n / 4).map(|i| cos(n / 4 - i)).collect(),
            )
        });
        Self {
            rotations,
            plans: [plan(n4), plan(n4 / 2), plan(n4 / 4), plan(n4 / 8)],
            window: celt_window(),
            folded: [0, 1].map(|_| vec![0.0; n4]),
            input: [0, 1].map(|_| vec![0.0; fft::scratch_len(n4)]),
            output: [0, 1].map(|_| vec![0.0; fft::scratch_len(n4)]),
        }
    }

    /// The MDCT of the `n / 2 + OVERLAP` samples of `input`, `n = 1920 >> shift`, into the
    /// `n / 2` coefficients `out[0], out[stride], ...` (`clt_mdct_forward`). Does nothing if
    /// either is too short.
    pub(super) fn forward(&mut self, input: &[f32], out: &mut [f32], shift: usize, stride: usize) {
        let n = N_MAX >> shift.min(3);
        let (n2, n4) = (n / 2, n / 4);
        if input.len() < n2 + OVERLAP || out.len() < stride * (n2 - 1) + 1 {
            return;
        }
        self.fold(input, n2, n4);
        let sine = 2.0 * std::f32::consts::PI * 0.125 / n as f32;
        let Some((t0, t1)) = self.rotations.get(shift) else {
            return;
        };
        let Some(plan) = self.plans.get(shift) else {
            return;
        };
        // The pre-rotation, each value put where the FFT reads it, real and imaginary parts
        // swapped so that the inverse FFT computes the forward one.
        let [re, im] = &self.folded;
        let [in_re, in_im] = &mut self.input;
        for ((a, b), &i) in in_re.iter_mut().zip(in_im.iter_mut()).zip(plan.inputs()) {
            // Places the FFT doesn't read hold n4; the tables of this size end there.
            let (Some(&x), Some(&y), Some(&c0), Some(&c1)) =
                (re.get(i), im.get(i), t0.get(i), t1.get(i))
            else {
                (*a, *b) = (0.0, 0.0);
                continue;
            };
            let yr = -x * c0 - y * c1;
            let yi = -y * c0 + x * c1;
            *b = yr + yi * sine;
            *a = yi - yr * sine;
        }
        let [out_re, out_im] = &mut self.output;
        fft::inverse(plan, (in_re, in_im), (out_re, out_im));
        let scale = 1.0 / n4 as f32;
        let rows = out_im.iter().zip(out_re.iter()).zip(t0.iter().zip(t1));
        for (i, ((&fr, &fi), (&c0, &c1))) in rows.take(n4).enumerate() {
            let (fr, fi) = (fr * scale, fi * scale);
            let yr = fi * c1 + fr * c0;
            let yi = fr * c1 - fi * c0;
            if let Some(o) = out.get_mut(2 * i * stride) {
                *o = yr - yi * sine;
            }
            if let Some(o) = out.get_mut(stride * (n2 - 1 - 2 * i)) {
                *o = yi + yr * sine;
            }
        }
    }

    /// Windows, shuffles and folds `n2 + OVERLAP` inputs into `n4` complex values.
    #[expect(
        clippy::indexing_slicing,
        reason = "forward checks the input holds n2 + OVERLAP samples; every index stays below"
    )]
    fn fold(&mut self, input: &[f32], n2: usize, n4: usize) {
        let w = &self.window;
        let [re, im] = &mut self.folded;
        let half = OVERLAP / 2;
        let quarter = OVERLAP / 4;
        // xp1 runs up from half the overlap, xp2 down from n2 - 1 past it, two at a time.
        let xp1 = |i: usize| half + 2 * i;
        let xp2 = |i: usize| n2 - 1 + half - 2 * i;
        for i in 0..quarter {
            let (wp1, wp2) = (half + 2 * i, half - 1 - 2 * i);
            re[i] = w[wp2] * input[xp1(i) + n2] + w[wp1] * input[xp2(i)];
            im[i] = w[wp1] * input[xp1(i)] - w[wp2] * input[xp2(i) - n2];
        }
        for i in quarter..n4 - quarter {
            re[i] = input[xp2(i)];
            im[i] = input[xp1(i)];
        }
        for i in n4 - quarter..n4 {
            let k = i - (n4 - quarter);
            let (wp1, wp2) = (2 * k, OVERLAP - 1 - 2 * k);
            re[i] = -w[wp1] * input[xp1(i) - n2] + w[wp2] * input[xp2(i)];
            im[i] = w[wp2] * input[xp1(i)] + w[wp1] * input[xp2(i) + n2];
        }
    }
}

#[cfg(test)]
mod tests;
