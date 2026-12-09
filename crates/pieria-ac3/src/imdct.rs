//! The inverse transform, window and overlap-add of ETSI TS 102 366, 6.9.4: 256 coefficients
//! give 256 new samples, from one 512-point IMDCT (`blksw` 0) or two 256-point ones whose
//! coefficients come interleaved (`blksw` 1), each through an N/4-point complex FFT between two
//! complex multiplications.
//!
//! The window is table 6.33's, computed rather than copied: a Kaiser-Bessel-derived window with
//! α = 5, which table 6.33 rounds to five decimals. The specification's factor of 2 in the
//! overlap-add is folded into it.

use crate::fft::Fft;

mod wide;

#[cfg(target_arch = "x86_64")]
pub(crate) use wide::Lane;
pub(crate) use wide::Long;

/// Samples per block, and coefficients.
pub(crate) const BLOCK: usize = 256;

/// A quarter of the 128 complex values of a long transform: one 64-entry half of `y`.
const HALF: usize = 64;

/// One input of the FFT, from the multiplication before it: `(X[odd] + i·X[even])·(c + i·s)`.
#[derive(Debug, Clone, Copy)]
struct Pre {
    even: u8,
    odd: u8,
    c: f32,
    s: f32,
}

/// A complex sequence of 64 values, or half of one of 128.
type Half<'a> = (&'a [f32], &'a [f32]);

/// The window, twiddles and FFTs, and a work buffer.
#[derive(Debug, Clone)]
pub(crate) struct Imdct {
    /// Twice table 6.33's window: the rising half of the 512-point window.
    window: [f32; BLOCK],
    /// `xcos1` and `xsin1` of 6.9.4.1, for 512 points.
    long_twiddle: [(f32, f32); 128],
    /// `xcos2` and `xsin2` of 6.9.4.2, for the 256-point transforms.
    short_twiddle: [(f32, f32); 64],
    long: Fft,
    short: Fft,
    /// The multiplication before the FFT, for each input in the order the FFT takes them: which
    /// coefficients make it, and its twiddle.
    long_pre: Vec<Pre>,
    short_pre: Vec<Pre>,
    /// The 512-point transform's tables for `crate::simd`'s hand-written AVX2 copy.
    wide: Long,
    /// The FFT's work: real parts, then imaginary parts; the short transforms use the first and
    /// second 64 of each.
    re: [f32; 128],
    im: [f32; 128],
}

impl Default for Imdct {
    fn default() -> Self {
        Self::new()
    }
}

impl Imdct {
    /// The tables.
    pub(crate) fn new() -> Self {
        let twiddle = |k: usize, n: f64| {
            let a = std::f64::consts::TAU * (8 * k + 1) as f64 / n;
            (-a.cos() as f32, -a.sin() as f32)
        };
        let long_twiddle: [(f32, f32); 128] = std::array::from_fn(|k| twiddle(k, 8.0 * 512.0));
        let short_twiddle: [(f32, f32); 64] = std::array::from_fn(|k| twiddle(k, 4.0 * 512.0));
        let (long, short) = (Fft::new(128), Fft::new(64));
        // Long: Z[k] = (X[N/2 − 2k − 1] + i·X[2k])·(xcos1[k] + i·xsin1[k]). Short, with
        // x1[k] = X[2k]: x1[2k] = X[4k] and x1[N/4 − 2k − 1] = X[N/2 − 4k − 2]; x2's are one on.
        let pre = |fft: &Fft, n: usize, step: usize, last: usize, tw: &[(f32, f32)]| {
            let mut table = vec![
                Pre {
                    even: 0,
                    odd: 0,
                    c: 0.0,
                    s: 0.0
                };
                n
            ];
            for (k, &(c, s)) in tw.iter().enumerate().take(n) {
                if let Some(slot) = table.get_mut(fft.place(k)) {
                    let (even, odd) = ((step * k) as u8, (last - step * k) as u8);
                    *slot = Pre { even, odd, c, s };
                }
            }
            table
        };
        Self {
            wide: Long::new(&long, &long_twiddle),
            window: kbd_window().map(|w| (2.0 * w) as f32),
            long_pre: pre(&long, 128, 2, 255, &long_twiddle),
            short_pre: pre(&short, 64, 4, 254, &short_twiddle),
            long_twiddle,
            short_twiddle,
            long,
            short,
            re: [0.0; 128],
            im: [0.0; 128],
        }
    }

    /// Turns the 256 coefficients `x` of a block into 256 samples in `out`, overlapping them
    /// with `delay`, which takes this block's second half for the next. `short` is `blksw`.
    /// Where the processor has wider vector instructions, the same code runs compiled for them
    /// (`crate::simd`), giving the same samples.
    pub(crate) fn run(
        &mut self,
        x: &[f32; BLOCK],
        short: bool,
        delay: &mut [f32; BLOCK],
        out: &mut [f32],
    ) {
        crate::simd::imdct(self, x, short, delay, out);
    }

    /// [`Imdct::run`] as plain Rust, inlined into its caller: `crate::simd`'s twin with `WIDE`
    /// false, calling the FFT as a function as it always did, and its code for wider
    /// instructions with `WIDE` true, with the FFT inlined so it is compiled for them too.
    #[inline(always)]
    pub(crate) fn run_scalar<const WIDE: bool>(
        &mut self,
        x: &[f32; BLOCK],
        short: bool,
        delay: &mut [f32; BLOCK],
        out: &mut [f32],
    ) {
        if short {
            self.short_pair::<WIDE>(x);
            let (re1, re2) = self.re.split_at(HALF);
            let (im1, im2) = self.im.split_at(HALF);
            first_half(&self.window, (re1, im1), (re1, im1), delay, out);
            second_half(&self.window, (re2, im2), (re2, im2), delay);
        } else {
            if !(WIDE && crate::simd::long(x, &self.wide, &mut self.re, &mut self.im)) {
                self.long_one::<WIDE>(x);
            }
            let (lo_r, hi_r) = self.re.split_at(HALF);
            let (lo_i, hi_i) = self.im.split_at(HALF);
            first_half(&self.window, (lo_r, lo_i), (hi_r, hi_i), delay, out);
            second_half(&self.window, (lo_r, lo_i), (hi_r, hi_i), delay);
        }
    }

    /// The 512-point transform up to its windowing: the complex multiplication, the FFT and the
    /// multiplication after it, leaving `y` in the work buffer.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn long_one<const WIDE: bool>(&mut self, x: &[f32; BLOCK]) {
        let at = |i: u8| x.get(usize::from(i)).copied().unwrap_or(0.0);
        let slots = self.re.iter_mut().zip(self.im.iter_mut());
        for ((r, i), p) in slots.zip(&self.long_pre) {
            let (even, odd) = (at(p.even), at(p.odd));
            (*r, *i) = (odd * p.c - even * p.s, even * p.c + odd * p.s);
        }
        if WIDE {
            self.long.run_inlined(&mut self.re, &mut self.im);
        } else {
            self.long.run(&mut self.re, &mut self.im);
        }
        rotate(&mut self.re, &mut self.im, &self.long_twiddle);
    }

    /// The same for the two 256-point transforms, leaving `y1` in the first 64 entries of
    /// the work buffer and `y2` in the second.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn short_pair<const WIDE: bool>(&mut self, x: &[f32; BLOCK]) {
        let (re1, re2) = self.re.split_at_mut(HALF);
        let (im1, im2) = self.im.split_at_mut(HALF);
        let at = |i: u8, by: usize| x.get(usize::from(i) + by).copied().unwrap_or(0.0);
        let slots = re1
            .iter_mut()
            .zip(im1.iter_mut())
            .zip(re2.iter_mut().zip(im2.iter_mut()));
        for (((r1, i1), (r2, i2)), p) in slots.zip(&self.short_pre) {
            let (even1, odd1, even2, odd2) =
                (at(p.even, 0), at(p.odd, 0), at(p.even, 1), at(p.odd, 1));
            (*r1, *i1) = (odd1 * p.c - even1 * p.s, even1 * p.c + odd1 * p.s);
            (*r2, *i2) = (odd2 * p.c - even2 * p.s, even2 * p.c + odd2 * p.s);
        }
        if WIDE {
            self.short.run_inlined(re1, im1);
            self.short.run_inlined(re2, im2);
        } else {
            self.short.run(re1, im1);
            self.short.run(re2, im2);
        }
        rotate(re1, im1, &self.short_twiddle);
        rotate(re2, im2, &self.short_twiddle);
    }
}

/// The multiplication after the FFT: each value by its twiddle.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn rotate(re: &mut [f32], im: &mut [f32], twiddle: &[(f32, f32)]) {
    for ((r, i), &(c, s)) in re.iter_mut().zip(im.iter_mut()).zip(twiddle) {
        (*r, *i) = (*r * c - *i * s, *i * c + *r * s);
    }
}

/// Windowing and de-interleaving for the block's first 256 samples, and the overlap-add: they
/// are added to `delay` into `out`.
/// `lo` and `hi` are the first and second halves of `y` (both `y1` for short transforms).
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn first_half(w: &[f32; BLOCK], lo: Half<'_>, hi: Half<'_>, delay: &[f32; BLOCK], out: &mut [f32]) {
    let (w0, w1) = w.split_at(BLOCK / 2);
    let (out0, out1) = out.split_at_mut((BLOCK / 2).min(out.len()));
    let (d0, d1) = delay.split_at(BLOCK / 2);
    // x[2n] = −yi[N/8 + n]·w[2n], x[2n + 1] = yr[N/8 − n − 1]·w[2n + 1]
    let first = out0
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(d0.as_chunks::<2>().0);
    let terms = w0
        .as_chunks::<2>()
        .0
        .iter()
        .zip(hi.1)
        .zip(lo.0.iter().rev());
    for ((o, d), ((w, &a), &b)) in first.zip(terms) {
        *o = [-a * w[0] + d[0], b * w[1] + d[1]];
    }
    // x[N/4 + 2n] = −yr[n]·w[N/4 + 2n], x[N/4 + 2n + 1] = yi[N/4 − n − 1]·w[N/4 + 2n + 1]
    let second = out1
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(d1.as_chunks::<2>().0);
    let terms = w1
        .as_chunks::<2>()
        .0
        .iter()
        .zip(lo.0)
        .zip(hi.1.iter().rev());
    for ((o, d), ((w, &a), &b)) in second.zip(terms) {
        *o = [-a * w[0] + d[0], b * w[1] + d[1]];
    }
}

/// Windowing and de-interleaving for the block's last 256 samples, kept in `delay` for the next
/// block.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn second_half(w: &[f32; BLOCK], lo: Half<'_>, hi: Half<'_>, delay: &mut [f32; BLOCK]) {
    let (w0, w1) = w.split_at(BLOCK / 2);
    let (d0, d1) = delay.split_at_mut(BLOCK / 2);
    // x[N/2 + 2n] = −yr[N/8 + n]·w[N/2 − 2n − 1], x[N/2 + 2n + 1] = yi[N/8 − n − 1]·w[N/2 − 2n − 2]
    let terms = w1
        .as_chunks::<2>()
        .0
        .iter()
        .rev()
        .zip(hi.0)
        .zip(lo.1.iter().rev());
    for (d, ((w, &a), &b)) in d0.as_chunks_mut::<2>().0.iter_mut().zip(terms) {
        *d = [-a * w[1], b * w[0]];
    }
    // x[3N/4 + 2n] = yi[n]·w[N/4 − 2n − 1], x[3N/4 + 2n + 1] = −yr[N/4 − n − 1]·w[N/4 − 2n − 2]
    let terms = w0
        .as_chunks::<2>()
        .0
        .iter()
        .rev()
        .zip(lo.1)
        .zip(hi.0.iter().rev());
    for (d, ((w, &a), &b)) in d1.as_chunks_mut::<2>().0.iter_mut().zip(terms) {
        *d = [a * w[1], -b * w[0]];
    }
}

/// The rising half of the 512-point Kaiser-Bessel-derived window with α = 5: the running sums
/// of a 257-point Kaiser window, normalised and square-rooted.
pub(crate) fn kbd_window() -> [f64; BLOCK] {
    let alpha = 5.0 * std::f64::consts::PI;
    let kaiser: Vec<f64> = (0..=BLOCK)
        .map(|j| {
            let t = 2.0 * j as f64 / BLOCK as f64 - 1.0;
            bessel_i0(alpha * (1.0 - t * t).max(0.0).sqrt())
        })
        .collect();
    let total: f64 = kaiser.iter().sum();
    let mut sum = 0.0;
    let mut window = [0.0; BLOCK];
    for (w, k) in window.iter_mut().zip(&kaiser) {
        sum += k;
        *w = (sum / total).sqrt();
    }
    window
}

/// The modified Bessel function of the first kind, order zero, from its power series.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = x / 2.0;
    for k in 1..100 {
        let f = half / f64::from(k);
        term *= f * f;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests;
