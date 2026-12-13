//! The pitch the pre-filter takes out before the transform and the decoder's post-filter puts
//! back (RFC 6716, 4.3.7.1): the reference float encoder's search on a signal downsampled by
//! two, whitened by a short prediction filter, then searched coarsely at a quarter of the rate,
//! refined, and checked for a period a whole fraction of the one found (`pitch.c`). Its
//! constants (the fractions checked, `SECOND_CHECK`, the lag window, the thresholds and
//! weights) are copied from that code; `LICENSE-RFC6716` holds the notice they came with.

use crate::celt::synthesis::GAINS;
use crate::celt::{MAX_PERIOD, MIN_PERIOD};

/// The signal at half the rate, smoothed and whitened (`pitch_downsample`): each channel's
/// `len` samples summed into `len / 2`.
pub(super) fn downsample(x: [&[f32]; 2], channels: usize, len: usize) -> Vec<f32> {
    let half = len / 2;
    let mut lp = vec![0f32; half];
    for ch in x.iter().take(channels) {
        let at = |i: usize| ch.get(i).copied().unwrap_or(0.0);
        for (i, v) in lp.iter_mut().enumerate() {
            let before = if i == 0 { 0.0 } else { at(2 * i - 1) };
            *v += 0.5 * (0.5 * (before + at(2 * i + 1)) + at(2 * i));
        }
    }
    let mut ac = autocorrelation(&lp);
    ac[0] *= 1.0001;
    for (i, a) in ac.iter_mut().enumerate().skip(1) {
        let w = 0.008 * i as f32;
        *a -= *a * w * w;
    }
    let mut lpc = lpc(&ac);
    let mut tmp = 1f32;
    for c in &mut lpc {
        tmp *= 0.9;
        *c *= tmp;
    }
    fir(&mut lp, &lpc);
    fir(&mut lp, &[0.8, 0.0, 0.0, 0.0]);
    lp
}

/// The autocorrelation of `x` at lags 0 to 4, plus a floor (`_celt_autocorr`).
fn autocorrelation(x: &[f32]) -> [f32; 5] {
    let mut ac = [0f32; 5];
    for (lag, a) in ac.iter_mut().enumerate() {
        *a = x.iter().zip(x.iter().skip(lag)).map(|(a, b)| a * b).sum();
    }
    ac[0] += 10.0;
    ac
}

/// Four prediction coefficients from an autocorrelation, by Levinson-Durbin, stopping once
/// the error is 30 dB down (`_celt_lpc`).
fn lpc(ac: &[f32; 5]) -> [f32; 4] {
    let mut lpc = [0f32; 4];
    let mut error = ac[0];
    if ac[0] == 0.0 {
        return lpc;
    }
    for i in 0..4 {
        let mut rr = 0f32;
        for j in 0..i {
            rr += lpc.get(j).copied().unwrap_or(0.0) * ac.get(i - j).copied().unwrap_or(0.0);
        }
        rr += ac.get(i + 1).copied().unwrap_or(0.0);
        let r = -rr / error;
        if let Some(c) = lpc.get_mut(i) {
            *c = r;
        }
        for j in 0..(i + 1) >> 1 {
            let (a, b) = (lpc.get(j).copied(), lpc.get(i - 1 - j).copied());
            if let (Some(a), Some(b)) = (a, b) {
                if let Some(c) = lpc.get_mut(j) {
                    *c = a + r * b;
                }
                if let Some(c) = lpc.get_mut(i - 1 - j) {
                    *c = b + r * a;
                }
            }
        }
        error -= r * r * error;
        if error < 0.001 * ac[0] {
            break;
        }
    }
    lpc
}

/// Filters `x` in place by `1 + num[0] z^-1 + ... + num[3] z^-4` (`celt_fir`).
fn fir(x: &mut [f32], num: &[f32; 4]) {
    let mut mem = [0f32; 4];
    for v in x.iter_mut() {
        let sum = *v + num.iter().zip(&mem).map(|(n, m)| n * m).sum::<f32>();
        mem = [*v, mem[0], mem[1], mem[2]];
        *v = sum;
    }
}

/// The two best lags of `xcorr` for `y` over `len` samples, each scored as its correlation
/// squared over the energy it is taken against (`find_best_pitch`).
fn best_two(xcorr: &[f32], y: &[f32], len: usize) -> [usize; 2] {
    let mut syy = 1f32;
    syy += y.iter().take(len).map(|v| v * v).sum::<f32>();
    let mut best_num = [-1f32; 2];
    let mut best_den = [0f32; 2];
    let mut best = [0, 1];
    for (i, &c) in xcorr.iter().enumerate() {
        if c > 0.0 {
            let num = c * c;
            if num * best_den[1] > best_num[1] * syy {
                if num * best_den[0] > best_num[0] * syy {
                    best_num[1] = best_num[0];
                    best_den[1] = best_den[0];
                    best[1] = best[0];
                    best_num[0] = num;
                    best_den[0] = syy;
                    best[0] = i;
                } else {
                    best_num[1] = num;
                    best_den[1] = syy;
                    best[1] = i;
                }
            }
        }
        let at = |j: usize| y.get(j).copied().unwrap_or(0.0);
        syy += at(i + len) * at(i + len) - at(i) * at(i);
        syy = syy.max(1.0);
    }
    best
}

/// The cross-correlation of the `len` samples of `x` with `y` from `lag` on.
fn correlate(x: &[f32], y: &[f32], lag: usize, len: usize) -> f32 {
    dot(
        x.get(..len).unwrap_or_default(),
        y.get(lag..lag + len).unwrap_or_default(),
    )
}

/// The dot product of `a` and `b`, over the shorter, summed in eight lanes so that it
/// vectorizes: the analysis isn't normative, so the order of the sum is free.
pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (
        a.get(..n).unwrap_or_default(),
        b.get(..n).unwrap_or_default(),
    );
    let (ca, ta) = a.as_chunks::<8>();
    let (cb, tb) = b.as_chunks::<8>();
    let mut acc = [0f32; 8];
    for (x, y) in ca.iter().zip(cb) {
        for ((s, &p), &q) in acc.iter_mut().zip(x).zip(y) {
            *s += p * q;
        }
    }
    let tail: f32 = ta.iter().zip(tb).map(|(p, q)| p * q).sum();
    acc.iter().sum::<f32>() + tail
}

/// The lag of `x_lp`'s best match in `y` within `max_pitch`, at the half rate, with a half-step
/// of refinement (`pitch_search`): `len` is at the full rate.
pub(super) fn search(x_lp: &[f32], y: &[f32], len: usize, max_pitch: usize) -> usize {
    let lag = len + max_pitch;
    let x4: Vec<f32> = x_lp.iter().step_by(2).take(len >> 2).copied().collect();
    let y4: Vec<f32> = y.iter().step_by(2).take(lag >> 2).copied().collect();
    let mut xcorr = vec![0f32; max_pitch >> 1];
    for (i, c) in xcorr.iter_mut().enumerate().take(max_pitch >> 2) {
        *c = correlate(&x4, &y4, i, len >> 2).max(-1.0);
    }
    let coarse = best_two(
        xcorr.get(..max_pitch >> 2).unwrap_or_default(),
        &y4,
        len >> 2,
    );
    for (i, c) in xcorr.iter_mut().enumerate() {
        *c = 0.0;
        let near = |p: usize| i.abs_diff(2 * p) <= 2;
        if !near(coarse[0]) && !near(coarse[1]) {
            continue;
        }
        *c = correlate(x_lp, y, i, len >> 1).max(-1.0);
    }
    let fine = best_two(&xcorr, y, len >> 1);
    let at = |i: usize| xcorr.get(i).copied().unwrap_or(0.0);
    let p = fine[0];
    let offset: isize = if p > 0 && p < (max_pitch >> 1) - 1 {
        let (a, b, c) = (at(p - 1), at(p), at(p + 1));
        if c - a > 0.7 * (b - a) {
            1
        } else if a - c > 0.7 * (b - c) {
            -1
        } else {
            0
        }
    } else {
        0
    };
    (2 * p as isize - offset).max(0) as usize
}

/// For each step k, the multiple of the period divided by k checked as well (`second_check`).
const SECOND_CHECK: [usize; 16] = [0, 0, 3, 2, 3, 2, 5, 2, 3, 2, 3, 2, 5, 2, 3, 2];

/// The pitch gain at period `t0`, after moving to a whole fraction of it where that correlates
/// well enough, with continuity from the period and gain before (`remove_doubling`). `x` holds
/// `MAX_PERIOD` samples of history then `n` samples, all at half the rate.
pub(super) fn remove_doubling(x: &[f32], n: usize, t0: &mut usize, prev: (usize, f32)) -> f32 {
    let (max, min) = (MAX_PERIOD / 2, MIN_PERIOD / 2);
    let n = n / 2;
    let prev_period = prev.0 / 2;
    let start = max;
    let half = (*t0 / 2).min(max - 1);
    // The n samples from `lag` before the frame's start.
    let from = |lag: usize| {
        x.get(start - lag.min(start)..start - lag.min(start) + n)
            .unwrap_or_default()
    };
    let dot = |a: usize, b: usize| dot(from(a), from(b));
    let xx = dot(0, 0);
    let mut best_xy = dot(0, half);
    let mut best_yy = dot(half, half);
    let g0 = best_xy / (1.0 + xx * best_yy).sqrt();
    let mut g = g0;
    let mut t = half;
    for k in 2..=15usize {
        let t1 = (2 * half + k) / (2 * k);
        if t1 < min {
            break;
        }
        let t1b = if k == 2 {
            if t1 + half > max { half } else { half + t1 }
        } else {
            (2 * SECOND_CHECK.get(k).copied().unwrap_or(0) * half + k) / (2 * k)
        };
        let xy = dot(0, t1) + dot(0, t1b);
        let yy = dot(t1, t1) + dot(t1b, t1b);
        let g1 = xy / (1.0 + 2.0 * xx * yy).sqrt();
        let cont = if t1.abs_diff(prev_period) <= 1 {
            prev.1
        } else if t1.abs_diff(prev_period) <= 2 && 5 * k * k < half {
            0.5 * prev.1
        } else {
            0.0
        };
        if g1 > 0.3 + 0.4 * g0 - cont {
            best_xy = xy;
            best_yy = yy;
            t = t1;
            g = g1;
        }
    }
    let mut pg = if best_yy <= best_xy {
        1.0
    } else {
        best_xy / (best_yy + 1.0)
    };
    let xcorr = [0, 1, 2].map(|k| dot(0, (t + k).saturating_sub(1)));
    let offset: isize = if xcorr[2] - xcorr[0] > 0.7 * (xcorr[1] - xcorr[0]) {
        1
    } else if xcorr[0] - xcorr[2] > 0.7 * (xcorr[1] - xcorr[2]) {
        -1
    } else {
        0
    };
    if pg > g {
        pg = g;
    }
    *t0 = ((2 * t as isize + offset).max(0) as usize).max(MIN_PERIOD);
    pg
}

/// The pre-filter: `y = x` plus a comb filter of `x` at period `t.1`, gains `g.1` and tap set
/// `tapset.1`, cross-faded over the window from `t.0`, `g.0` and `tapset.0` (`comb_filter`,
/// not in place). `x` holds `MAX_PERIOD` samples of history before the `y.len()` it filters.
pub(super) fn comb(
    y: &mut [f32],
    x: &[f32],
    t: (usize, usize),
    g: (f32, f32),
    tapset: (usize, usize),
    window: &[f32],
) {
    let taps = |gain: f32, set: usize| {
        GAINS
            .get(set)
            .copied()
            .unwrap_or([0.0; 3])
            .map(|c| gain * c)
    };
    let (old, new) = (taps(g.0, tapset.0), taps(g.1, tapset.1));
    let at = |i: usize| x.get(i).copied().unwrap_or(0.0);
    let filter = |g: [f32; 3], i: usize, t: usize| {
        let p = MAX_PERIOD + i - t;
        g[0] * at(p) + g[1] * (at(p - 1) + at(p + 1)) + g[2] * (at(p - 2) + at(p + 2))
    };
    for (i, out) in y.iter_mut().enumerate() {
        let here = at(MAX_PERIOD + i);
        *out = match window.get(i) {
            Some(&w) => {
                let f = w * w;
                here + (1.0 - f) * filter(old, i, t.0) + f * filter(new, i, t.1)
            }
            None => here + filter(new, i, t.1),
        };
    }
}

#[cfg(test)]
mod tests;
