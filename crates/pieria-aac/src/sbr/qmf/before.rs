//! The banks' modulation as it was before its turns ran on all of a slot's values at once: each
//! value turned and put in its place in the FFT's input one at a time. The tests check that
//! the modulation gives these bits.

use super::{
    Complex, Fft, LOW, PERIOD, POINTS, SBR_QMF_ANALYSIS_PHASE, SUBBANDS, bit_reversed, rotate, turn,
};

/// Puts `(re, im)` in the FFT's input at `to`.
fn place(re: &mut [f32; POINTS], im: &mut [f32; POINTS], to: u8, value: (f32, f32)) {
    re[usize::from(to)] = value.0;
    im[usize::from(to)] = value.1;
}

/// One analysis slot's subbands from its 64 folded sums.
pub(super) fn analysis(folded: &[f32; 64], slot: &mut [Complex; LOW]) {
    let pi = std::f64::consts::PI;
    let phase = SBR_QMF_ANALYSIS_PHASE;
    let pre: Vec<_> = (0..POINTS).map(|s| turn(pi * s as f64 / 64.0)).collect();
    let post: Vec<_> = (0..POINTS)
        .map(|j| {
            let even = pi * (2.0 * j as f64 + 0.5) * phase / 32.0;
            if j < POINTS / 2 {
                turn(even)
            } else {
                turn(2.0 * pi * phase - even)
            }
        })
        .collect();
    let (order, fft) = (bit_reversed(), Fft::new(POINTS));
    let (low, high) = folded.split_at(POINTS);
    let (mut re, mut im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    for (((&a, &b), &turn), &to) in low.iter().zip(high).zip(&pre).zip(&order) {
        place(&mut re, &mut im, to, rotate(a, b, turn));
    }
    fft.run(&mut re, &mut im);
    let outputs = || re.iter().zip(&im).zip(&post);
    for (sample, ((&r, &i), &turn)) in slot.iter_mut().step_by(2).zip(outputs()) {
        let (re, im) = rotate(r, i, turn);
        *sample = Complex { re, im };
    }
    let second = outputs().skip(POINTS / 2);
    for (sample, ((&r, &i), &turn)) in slot.iter_mut().rev().step_by(2).zip(second) {
        let (re, im) = rotate(r, -i, turn);
        *sample = Complex { re, im };
    }
}

/// One synthesis slot's modulated sums `v` from its 64 subbands.
pub(super) fn synthesis(slot: &[Complex; SUBBANDS], v: &mut [f32; PERIOD]) {
    let pi = std::f64::consts::PI;
    let pre: Vec<_> = (0..POINTS).map(|j| turn(pi * j as f64 / 64.0)).collect();
    let post: Vec<_> = (0..POINTS)
        .map(|k| turn(pi * (4.0 * k as f64 + 1.0) / 256.0))
        .collect();
    let (order, fft) = (bit_reversed(), Fft::new(POINTS));
    let (mut p_re, mut p_im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    let (mut q_re, mut q_im) = ([0.0f32; POINTS], [0.0f32; POINTS]);
    let pairs = slot.iter().step_by(2).zip(slot.iter().rev().step_by(2));
    for (((low, high), &turn), &to) in pairs.zip(&pre).zip(&order) {
        let sum = rotate(low.re + high.im, -(high.re + low.im), turn);
        let difference = rotate(low.re - high.im, low.im - high.re, turn);
        place(&mut p_re, &mut p_im, to, sum);
        place(&mut q_re, &mut q_im, to, difference);
    }
    fft.run(&mut p_re, &mut p_im);
    fft.run(&mut q_re, &mut q_im);
    let (low, high) = v.split_at_mut(SUBBANDS);
    let (low, high) = (low.as_chunks_mut::<2>().0, high.as_chunks_mut::<2>().0);
    let p = p_re.iter().zip(&p_im).zip(&post);
    let q = q_re.iter().zip(&q_im).zip(&post);
    for (([l, _], [h, _]), ((&r, &i), &turn)) in low.iter_mut().zip(high.iter_mut()).zip(q) {
        let (re, im) = rotate(r, i, turn);
        (*l, *h) = (re, -im);
    }
    let backwards = low.iter_mut().rev().zip(high.iter_mut().rev());
    for (([_, l], [_, h]), ((&r, &i), &turn)) in backwards.zip(p) {
        let (re, im) = rotate(r, i, turn);
        (*l, *h) = (im, -re);
    }
}
