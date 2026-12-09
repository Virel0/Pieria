//! The 512-point transform's tables laid out for its hand-written AVX2 copy in `crate::simd`,
//! which holds the 128-point FFT's values eight to a register: the FFT's position p (input k
//! = p with its seven bits reversed) sits, until its stage of 16, in register k / 8 at lane
//! k % 8; a transpose then moves it, for its stage of 16 and its radix-2 stage, to register
//! (p3, λ) at lane ρ, with λ = 4 p4 + 2 p5 + p6 and ρ = 4 p0 + 2 p1 + p2, p's bits p6 to p0.
//! The twiddles of those two stages are laid out by lane so; the others are by register.

use crate::fft::Fft;

/// Eight lanes of one value.
pub(crate) type Lane = [f32; 8];

/// What the AVX2 copy of [`super::Imdct`]'s 512-point transform reads besides its input.
#[derive(Debug, Clone)]
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // Only x86-64 has the copy.
pub(crate) struct Long {
    /// `xcos1` and `xsin1` of 6.9.4.1 by k: the cosines, then the sines.
    pub(crate) turns: [[f32; 128]; 2],
    /// The radix-4 stage joining transforms of 4 points: for each j < 4, W^j, W^2j and W^3j,
    /// each a real part then an imaginary part.
    pub(crate) four: [[f32; 6]; 4],
    /// The radix-4 stage joining transforms of 16 points, for p3 = 0 and 1: W^j, W^2j and
    /// W^3j as above, each lane ρ taking j = 8 p3 + 4 p2 + 2 p1 + p0.
    pub(crate) sixteen: [[Lane; 6]; 2],
    /// The radix-2 stage, for p3 = 0 and 1, then for λ = 0, 2, 4 and 6: e^(2πij/128), a
    /// cosine and a sine, each lane ρ taking j = 32 p5 + 16 p4 + 8 p3 + 4 p2 + 2 p1 + p0.
    pub(crate) last: [[[Lane; 2]; 4]; 2],
}

/// The three bits of `x` reversed.
fn rev3(x: usize) -> usize {
    (x & 1) << 2 | (x & 2) | (x >> 2 & 1)
}

impl Long {
    /// The tables of the 512-point transform, whose FFT is `fft` and whose twiddles before and
    /// after it are `twiddles`.
    pub(crate) fn new(fft: &Fft, twiddles: &[(f32, f32); 128]) -> Self {
        let turns = [twiddles.map(|t| t.0), twiddles.map(|t| t.1)];
        let parts = |w: &crate::fft::Twiddle| [w.r1, w.i1, w.r2, w.i2, w.r3, w.i3];
        let four = std::array::from_fn(|j| fft.stage(4).get(j).map(parts).unwrap_or_default());
        let sixteen = std::array::from_fn(|p3| {
            let by_lane: [[f32; 6]; 8] = std::array::from_fn(|rho| {
                let j = 8 * p3 + rev3(rho);
                fft.stage(16).get(j).map(parts).unwrap_or_default()
            });
            std::array::from_fn(|part| {
                by_lane.map(|values| values.get(part).copied().unwrap_or_default())
            })
        });
        let last = std::array::from_fn(|p3| {
            std::array::from_fn(|half_lambda: usize| {
                // λ = 2 half_lambda = 4 p4 + 2 p5.
                let (p4, p5) = (half_lambda >> 1, half_lambda & 1);
                let w: [(f32, f32); 8] = std::array::from_fn(|rho| {
                    let j = 32 * p5 + 16 * p4 + 8 * p3 + rev3(rho);
                    fft.last().get(j).copied().unwrap_or_default()
                });
                [w.map(|t| t.0), w.map(|t| t.1)]
            })
        });
        Self {
            turns,
            four,
            sixteen,
            last,
        }
    }
}
