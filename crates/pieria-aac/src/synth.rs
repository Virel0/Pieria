//! From a channel's spectrum to its samples: the inverse MDCT (Vorbis's, the same transform
//! unscaled), the windows each sequence and shape give, and the overlap with the frame before
//! (`docs/observations/aac-tables.md`, "Windows").

use std::sync::OnceLock;

use pieria_vorbis::{Imdct, ImdctWork};

use crate::tables;

/// The rising halves of the windows: long and short, by shape (0 sine, 1 Kaiser-Bessel-
/// derived), and the two transforms.
#[derive(Debug)]
struct Shared {
    long: [Vec<f32>; 2],
    short: [Vec<f32>; 2],
    imdct_long: Imdct,
    imdct_short: Imdct,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        let (long_alpha, short_alpha) = tables::KBD_ALPHA;
        Shared {
            long: [sine(2048), kbd(2048, long_alpha)],
            short: [sine(256), kbd(256, short_alpha)],
            imdct_long: Imdct::new(2048),
            imdct_short: Imdct::new(256),
        }
    })
}

/// The rising half of the decoder's long (`long`) or short window of shape `shape` (0 sine, 1
/// Kaiser-Bessel-derived), which the encoder's forward transform windows with too.
pub(crate) fn rising(long: bool, shape: usize) -> &'static [f32] {
    let s = shared();
    half(if long { &s.long } else { &s.short }, shape)
}

/// The rising half of the sine window of length `n`: sin(pi (i + 1/2) / n).
fn sine(n: usize) -> Vec<f32> {
    (0..n / 2)
        .map(|i| (std::f64::consts::PI * (i as f64 + 0.5) / n as f64).sin() as f32)
        .collect()
}

/// The rising half of the Kaiser-Bessel-derived window of length `n`: the square root of the
/// running sum of a Kaiser window of n/2 + 1 points with this alpha, over its whole sum.
fn kbd(n: usize, alpha: f64) -> Vec<f32> {
    let half = n / 2;
    let kaiser: Vec<f64> = (0..=half)
        .map(|j| {
            let x = 2.0 * j as f64 / half as f64 - 1.0;
            bessel_i0(std::f64::consts::PI * alpha * (1.0 - x * x).max(0.0).sqrt())
        })
        .collect();
    let total: f64 = kaiser.iter().sum();
    let mut acc = 0.0;
    kaiser
        .iter()
        .take(half)
        .map(|k| {
            acc += k;
            (acc / total).sqrt() as f32
        })
        .collect()
}

/// The modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..64 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
        if term < 1e-20 * sum {
            break;
        }
    }
    sum
}

/// One channel's state between frames.
#[derive(Debug, Clone)]
pub(crate) struct Synth {
    /// The second half of the last frame's windowed transform.
    overlap: Vec<f32>,
    /// The last frame's window shape.
    shape: usize,
    /// The frame's windowed transform, and the transform's work space.
    buffer: Vec<f32>,
    block: Vec<f32>,
    work: ImdctWork,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            overlap: vec![0.0; 1024],
            shape: 0,
            buffer: vec![0.0; 2048],
            block: vec![0.0; 256],
            work: ImdctWork::default(),
        }
    }
}

impl Synth {
    /// Turns `spectrum` (window sequence `sequence`, shape `shape`) into 1024 samples in `out`.
    pub(crate) fn run(&mut self, spectrum: &[f32], sequence: u8, shape: u8, out: &mut [f32]) {
        self.run_on::<false>(spectrum, sequence, shape, out);
    }

    /// [`Synth::run`] inlined into its caller; where `WIDE`, `crate::simd`'s copy for AVX2,
    /// with the windowing inlined too.
    #[inline(always)]
    pub(crate) fn run_on<const WIDE: bool>(
        &mut self,
        spectrum: &[f32],
        sequence: u8,
        shape: u8,
        out: &mut [f32],
    ) {
        let s = shared();
        let (prev, cur) = (self.shape, usize::from(shape & 1));
        let buf = &mut self.buffer;
        if sequence == 2 {
            buf.fill(0.0);
            for w in 0..8 {
                let coefs = spectrum.get(w * 128..w * 128 + 128).unwrap_or_default();
                s.imdct_short
                    .inverse(coefs, &mut self.block, &mut self.work);
                let rise = half(&s.short, if w == 0 { prev } else { cur });
                let fall = half(&s.short, cur);
                let at = 448 + 128 * w;
                for (i, (y, &x)) in buf.iter_mut().skip(at).zip(&self.block).enumerate() {
                    let gain = if i < 128 {
                        rise.get(i)
                    } else {
                        fall.get(255 - i)
                    };
                    *y += x * gain.copied().unwrap_or(0.0);
                }
            }
        } else {
            s.imdct_long.inverse(spectrum, buf, &mut self.work);
            if WIDE {
                window_long_inlined(buf, sequence, s, prev, cur);
            } else {
                window_long(buf, sequence, s, prev, cur);
            }
        }
        for ((o, &y), &old) in out.iter_mut().zip(buf.iter()).zip(&self.overlap) {
            *o = y + old;
        }
        if let Some(second) = buf.get(1024..) {
            self.overlap.copy_from_slice(second);
        }
        self.shape = cur;
    }
}

/// The rising half of shape `shape` among `halves`.
fn half(halves: &[Vec<f32>; 2], shape: usize) -> &[f32] {
    halves.get(shape).map_or(&[], Vec::as_slice)
}

/// Windows a long, start or stop frame's 2048 samples: the rising half takes the shape of the
/// frame before (`prev`), the falling half the frame's own (`cur`).
fn window_long(buf: &mut [f32], sequence: u8, s: &Shared, prev: usize, cur: usize) {
    window_long_inlined(buf, sequence, s, prev, cur);
}

/// [`window_long`] inlined into its caller.
#[inline(always)]
fn window_long_inlined(buf: &mut [f32], sequence: u8, s: &Shared, prev: usize, cur: usize) {
    let (rise, fall) = (half(&s.long, prev), half(&s.long, cur));
    let (first, second) = buf.split_at_mut(1024);
    if sequence == 3 {
        // Stop: zeros, a short window's rising half, then flat.
        for (i, y) in first.iter_mut().enumerate() {
            *y *= match i {
                0..448 => 0.0,
                448..576 => half(&s.short, prev).get(i - 448).copied().unwrap_or(0.0),
                _ => 1.0,
            };
        }
    } else {
        for (y, &w) in first.iter_mut().zip(rise) {
            *y *= w;
        }
    }
    if sequence == 1 {
        // Start: flat, a short window's falling half, then zeros.
        for (i, y) in second.iter_mut().enumerate() {
            *y *= match i {
                0..448 => 1.0,
                448..576 => half(&s.short, cur).get(575 - i).copied().unwrap_or(0.0),
                _ => 0.0,
            };
        }
    } else {
        for (y, &w) in second.iter_mut().zip(fall.iter().rev()) {
            *y *= w;
        }
    }
}

#[cfg(test)]
mod tests;
