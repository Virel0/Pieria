//! The turns of a bank's modulation laid out for the hand-written AVX2 copy in `crate::simd`:
//! the turns before the FFT by the input they turn, in order, rather than in the FFT's
//! bit-reversed input order, and the twiddles of the 32-point `pieria_vorbis::Fft`, computed
//! as it computes them, so that the copy does the same arithmetic on the same values. The
//! copy holds each block of eight of the FFT's last stages and outputs with its values in the
//! order [`LANE`] gives, so the twiddles of those stages and the turns after the FFT are laid
//! out so too.

use std::f64::consts::PI;

use super::{POINTS, Turns};

/// Cosines then sines of eight angles, one per lane of a 256-bit register.
pub(crate) type Lanes8 = [[f32; 8]; 2];

/// Which value of its block of eight each lane holds in the FFT's last stages and output:
/// the even ones, then the odd ones.
pub(crate) const LANE: [usize; 8] = [0, 2, 4, 6, 1, 3, 5, 7];

/// What the AVX2 copy of a bank's modulation reads besides its slot.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // Only x86-64 has the copy.
pub(crate) struct Kernel {
    /// The turn before the FFT of input s, s in order.
    pub(crate) pre: Turns,
    /// The turn after it of output j, each block of eight in [`LANE`]'s order.
    pub(crate) post: Turns,
    /// The FFT's radix-2 pass of 8, e^(2πi j/8) for j < 4: j = 0 four times, then j = 1
    /// four times, then j = 2 and j = 3 so.
    pub(crate) w8: [Lanes8; 2],
    /// e^(2πi j/32), j < 8, in [`LANE`]'s order: the radix-4 pass of 32, its stage of 32.
    pub(crate) w1: Lanes8,
    /// e^(2πi 2j/32), j < 8, in [`LANE`]'s order: the radix-4 pass of 32, its stage of 16.
    pub(crate) w2: Lanes8,
}

/// The FFT's twiddle e^(2πi j step / s), as `pieria_vorbis::Fft::new` computes it.
fn twiddle(s: usize, step: usize, j: usize) -> (f32, f32) {
    let a = 2.0 * PI * (j * step) as f64 / s as f64;
    (a.cos() as f32, a.sin() as f32)
}

/// The cosines and sines of `turn(j)` for each lane j.
fn lanes(turn: impl Fn(usize) -> (f32, f32)) -> Lanes8 {
    let both: [(f32, f32); 8] = std::array::from_fn(turn);
    [both.map(|t| t.0), both.map(|t| t.1)]
}

impl Kernel {
    /// The tables for a bank whose turns before the FFT are `pre`, in the FFT's input order,
    /// input t taking value `order[t]`, and whose turns after it are `post`.
    pub(crate) fn new(pre: &Turns, order: &[u8; POINTS], post: &Turns) -> Self {
        let mut in_order = [[0.0f32; POINTS]; 2];
        for (t, &s) in order.iter().enumerate() {
            for (to, from) in in_order.iter_mut().zip(pre) {
                if let (Some(to), Some(&from)) = (to.get_mut(usize::from(s)), from.get(t)) {
                    *to = from;
                }
            }
        }
        let mut laid_out = [[0.0f32; POINTS]; 2];
        for (to, from) in laid_out.iter_mut().zip(post) {
            let blocks = to.as_chunks_mut::<8>().0.iter_mut();
            for (to, from) in blocks.zip(from.as_chunks::<8>().0) {
                for (t, &j) in to.iter_mut().zip(&LANE) {
                    *t = from.get(j).copied().unwrap_or_default();
                }
            }
        }
        let lane = |j: usize| LANE.get(j).copied().unwrap_or_default();
        Self {
            pre: in_order,
            post: laid_out,
            w8: [0, 2].map(|e| lanes(|l| twiddle(8, 1, e + l / 4))),
            w1: lanes(|l| twiddle(32, 1, lane(l))),
            w2: lanes(|l| twiddle(32, 2, lane(l))),
        }
    }
}
