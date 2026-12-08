//! The code compiled for wider instructions beside its twin, for the `aac_twins` fuzz target
//! and the tests to compare (see `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::sbr::adjust::slot;
use crate::sbr::qmf::{self, Complex};
use crate::sbr::whiten::{self, COLUMN, LANES, Lanes};
use crate::sbr::{Element, OUTPUT};

/// What an SBR element decodes: one channel, a pair, or one channel given as two with
/// parametric stereo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A single channel.
    Single,
    /// A channel pair.
    Pair,
    /// A single channel given as two, with parametric stereo where its data carries it.
    Stereo,
}

/// Decodes `frames`, each a fill element's SBR data (None for a frame without) and the core's
/// 1024 samples per channel, planar, with an SBR element of `kind` at core sample rate index
/// `rate`, frame after frame with its state carried: by the code for wider instructions where
/// this processor has it, and by the twin. Gives every frame's output, one after the other.
pub fn sbr_frames(
    rate: usize,
    kind: Kind,
    frames: &[(Option<&[u8]>, &[f32])],
) -> (Option<Vec<f32>>, Vec<f32>) {
    let run = |wide: bool| {
        let mut element = match kind {
            Kind::Single => Element::new(rate, false),
            Kind::Pair => Element::new(rate, true),
            Kind::Stereo => Element::new_stereo(rate),
        };
        let channels = if kind == Kind::Single { 1 } else { 2 };
        let mut out = vec![0.0; OUTPUT * channels];
        let mut all = Vec::with_capacity(out.len() * frames.len());
        for &(fill, core) in frames {
            if wide {
                crate::simd::sbr_frame(&mut element, fill, core, &mut out);
            } else {
                element.frame_inlined::<false>(fill, core, &mut out);
            }
            all.extend_from_slice(&out);
        }
        all
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}

/// The analysis bank's window sums of 320 window taps and 320 samples: `values` in that
/// order, zeros past its end.
pub fn fold(values: &[f32]) -> (Option<[f32; 64]>, [f32; 64]) {
    let mut all = [0.0f32; 640];
    for (a, v) in all.iter_mut().zip(values) {
        *a = *v;
    }
    let (backwards, span) = all.split_at(320);
    let wide = crate::simd::wide().then(|| crate::simd::fold(backwards, span));
    (wide, qmf::fold_inlined(backwards, span))
}

/// One slot of the copies' whitening for `values.len() / 10` subbands: x(l), x(l - 1) and
/// x(l - 2) as complex values, then c0 and c1, real and imaginary parts apart.
pub fn whiten(values: &[f32]) -> (Option<Vec<Complex>>, Vec<Complex>) {
    let n = values.len() / 10;
    let complex = |k: usize| -> Vec<Complex> {
        (0..n)
            .map(|i| Complex {
                re: values.get(k * 2 * n + 2 * i).copied().unwrap_or_default(),
                im: values
                    .get(k * 2 * n + 2 * i + 1)
                    .copied()
                    .unwrap_or_default(),
            })
            .collect()
    };
    let (x0, x1, x2) = (complex(0), complex(1), complex(2));
    let taps: [&[f32]; 4] =
        std::array::from_fn(|k| values.get((6 + k) * n..(7 + k) * n).unwrap_or_default());
    let run = |wide: bool| {
        let mut out = vec![Complex::default(); n];
        if wide {
            crate::simd::whiten(&mut out, (&x0, &x1, &x2), taps);
        } else {
            whiten::whiten_inlined(&mut out, (&x0, &x1, &x2), taps);
        }
        out
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}

/// The sums of the copies' predictions over a column of four subbands' slots: `values` the
/// real parts, slot by slot, then the imaginary parts, zeros past its end.
pub fn sums(values: &[f64]) -> (Option<[[Lanes; 2]; 5]>, [[Lanes; 2]; 5]) {
    let (mut re, mut im) = ([[0.0; LANES]; COLUMN], [[0.0; LANES]; COLUMN]);
    let mut given = values.iter();
    for x in re.iter_mut().chain(im.iter_mut()).flatten() {
        *x = given.next().copied().unwrap_or_default();
    }
    let wide = crate::simd::wide().then(|| crate::simd::sums(&re, &im));
    (wide, whiten::sums_inlined(&re, &im))
}

/// One run of the adjustment for `values.len() / 9` subbands: each subband's value as a
/// complex value, its gain, noise level and sinusoid level, its noise table value and its
/// sinusoid's turn.
pub fn adjust_run(values: &[f32]) -> (Option<Vec<Complex>>, Vec<Complex>) {
    let n = values.len() / 9;
    let part = |k: usize| values.get(k * n..(k + 1) * n).unwrap_or_default();
    let pairs = |k: usize| -> Vec<[f32; 2]> {
        let v = values.get(k * n..(k + 2) * n).unwrap_or_default();
        v.as_chunks::<2>().0.to_vec()
    };
    let start: Vec<Complex> = pairs(0)
        .iter()
        .map(|&[re, im]| Complex { re, im })
        .collect();
    let (table, turns) = (pairs(5), pairs(7));
    let levels = (part(2), part(3), part(4));
    let run = |wide: bool| {
        let mut x = start.clone();
        if wide {
            crate::simd::adjust_run(&mut x, levels, &table, &turns);
        } else {
            slot::adjust_run_inlined(&mut x, levels, &table, &turns);
        }
        x
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}
