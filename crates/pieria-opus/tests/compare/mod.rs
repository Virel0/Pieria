//! The quality metric of RFC 6716's `opus_compare` (appendix A), which decides whether a
//! decoder passes a test vector: a perceptually weighted difference between the spectra of a
//! reference and a decoded output, as a percentage that must not be negative.
//!
//! Written from the RFC's description and its comparison tool: band energies of 480-sample
//! Hann windows every 120 samples, masked across frequency and time, and the per-bin ratio of
//! decoded to reference power penalised as `r - ln(r) - 1`.

#![allow(
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    reason = "a test helper over sizes it checks"
)]

const BANDS: [usize; 22] = [
    0, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 68, 80, 96, 120, 156, 200,
];
const NBANDS: usize = 21;
const NFREQS: usize = 240;
const WIN: usize = 480;
const STEP: usize = 120;

/// Power spectra of each window of `x` (`channels` interleaved), and per-band energies.
fn band_energy(x: &[f32], channels: usize, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let pi = std::f32::consts::PI;
    let window: Vec<f32> = (0..WIN)
        .map(|j| 0.5 - 0.5 * ((2.0 * pi / (WIN - 1) as f32) * j as f32).cos())
        .collect();
    let cos: Vec<f32> = (0..WIN)
        .map(|j| ((2.0 * pi / WIN as f32) * j as f32).cos())
        .collect();
    let sin: Vec<f32> = (0..WIN)
        .map(|j| ((2.0 * pi / WIN as f32) * j as f32).sin())
        .collect();
    let mut ps = vec![0f32; frames * NFREQS * channels];
    let mut out = vec![0f32; frames * NBANDS * channels];
    let mut buf = vec![0f32; WIN * channels];
    for xi in 0..frames {
        for c in 0..channels {
            for k in 0..WIN {
                buf[c * WIN + k] = window[k] * x[(xi * STEP + k) * channels + c];
            }
        }
        let mut xj = 0;
        for bi in 0..NBANDS {
            let mut p = [0f32; 2];
            while xj < BANDS[bi + 1] {
                for c in 0..channels {
                    let (mut re, mut im) = (0f32, 0f32);
                    let mut ti = 0;
                    for k in 0..WIN {
                        re += cos[ti] * buf[c * WIN + k];
                        im -= sin[ti] * buf[c * WIN + k];
                        ti += xj;
                        if ti >= WIN {
                            ti -= WIN;
                        }
                    }
                    let v = re * re + im * im + 100_000.0;
                    ps[(xi * NFREQS + xj) * channels + c] = v;
                    p[c] += v;
                }
                xj += 1;
            }
            for c in 0..channels {
                out[(xi * NBANDS + bi) * channels + c] = p[c] / (BANDS[bi + 1] - BANDS[bi]) as f32;
            }
        }
    }
    (ps, out)
}

/// The quality of `decoded` against `reference`, both 48 kHz 16-bit samples; `reference` is
/// stereo, and is mixed to mono when `channels` is 1. `None` if their lengths differ.
pub fn quality(reference: &[i16], decoded: &[i16], channels: usize) -> Option<f64> {
    let mut x: Vec<f32> = reference.iter().map(|&s| f32::from(s)).collect();
    if channels == 1 {
        x = x.chunks(2).map(|p| 0.5 * (p[0] + p[1])).collect();
    }
    let y: Vec<f32> = decoded.iter().map(|&s| f32::from(s)).collect();
    if x.len() != y.len() || x.len() / channels < WIN {
        return None;
    }
    let len = x.len() / channels;
    let frames = (len - WIN + STEP) / STEP;
    let (mut xs, mut xb) = band_energy(&x, channels, frames);
    let (mut ys, _) = band_energy(&y, channels, frames);
    let c = channels;
    for xi in 0..frames {
        for bi in 1..NBANDS {
            for ci in 0..c {
                xb[(xi * NBANDS + bi) * c + ci] += 0.1 * xb[(xi * NBANDS + bi - 1) * c + ci];
            }
        }
        for bi in (0..NBANDS - 1).rev() {
            for ci in 0..c {
                xb[(xi * NBANDS + bi) * c + ci] += 0.03 * xb[(xi * NBANDS + bi + 1) * c + ci];
            }
        }
        if xi > 0 {
            for bi in 0..NBANDS {
                for ci in 0..c {
                    xb[(xi * NBANDS + bi) * c + ci] += 0.5 * xb[((xi - 1) * NBANDS + bi) * c + ci];
                }
            }
        }
        if c == 2 {
            for bi in 0..NBANDS {
                let l = xb[(xi * NBANDS + bi) * c];
                let r = xb[(xi * NBANDS + bi) * c + 1];
                xb[(xi * NBANDS + bi) * c] += 0.01 * r;
                xb[(xi * NBANDS + bi) * c + 1] += 0.01 * l;
            }
        }
        for bi in 0..NBANDS {
            for xj in BANDS[bi]..BANDS[bi + 1] {
                for ci in 0..c {
                    let m = 0.1 * xb[(xi * NBANDS + bi) * c + ci];
                    xs[(xi * NFREQS + xj) * c + ci] += m;
                    ys[(xi * NFREQS + xj) * c + ci] += m;
                }
            }
        }
    }
    // Each frame's spectrum becomes the sum of it and the frame before.
    for bi in 0..NBANDS {
        for xj in BANDS[bi]..BANDS[bi + 1] {
            for ci in 0..c {
                let mut xtmp = xs[xj * c + ci];
                let mut ytmp = ys[xj * c + ci];
                for xi in 1..frames {
                    let at = (xi * NFREQS + xj) * c + ci;
                    let (x2, y2) = (xs[at], ys[at]);
                    xs[at] += xtmp;
                    ys[at] += ytmp;
                    xtmp = x2;
                    ytmp = y2;
                }
            }
        }
    }
    let mut err = 0f64;
    for xi in 0..frames {
        let mut ef = 0f64;
        for bi in 0..NBANDS {
            let mut eb = 0f64;
            for xj in BANDS[bi]..BANDS[bi + 1] {
                for ci in 0..c {
                    let at = (xi * NFREQS + xj) * c + ci;
                    let re = f64::from(ys[at] / xs[at]);
                    let mut im = (re - re.ln() - 1.0) as f32;
                    if (79..=81).contains(&xj) {
                        im *= 0.1;
                    }
                    if xj == 80 {
                        im *= 0.1;
                    }
                    eb += f64::from(im);
                }
            }
            eb /= ((BANDS[bi + 1] - BANDS[bi]) * c) as f64;
            ef += eb * eb;
        }
        ef /= NBANDS as f64;
        ef *= ef;
        err += ef * ef;
    }
    let err = (err / frames as f64).powf(1.0 / 16.0);
    Some(100.0 * (1.0 - 0.5 * (1.0 + err).ln() / 1.13f64.ln()))
}
