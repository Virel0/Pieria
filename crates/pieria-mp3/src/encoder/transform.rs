//! The forward transforms, the decoder's synthesis run backwards (`docs/observations/
//! mp3-synthesis.md`): the polyphase analysis filter bank with the measured window, odd subbands'
//! odd slots negated, the forward MDCT of each subband with the block type's window (long, or
//! three short windows of 12), and the alias butterflies undone, so the decoder's alias reduction
//! gives the transform's lines back.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::hybrid::{butterflies, windows};
use crate::tables::synthesis::SYNTHESIS_WINDOW;

/// Samples a granule's analysis reaches back before its first new sample: the window's 512
/// taps less the 32 samples of a slot.
pub(crate) const HISTORY: usize = 480;

/// Samples the decoder's output runs behind the analysis's input.
pub(crate) const DELAY: usize = 1056;

/// One granule's subband samples: 18 slots of 32 subbands.
pub(crate) type Slots = [[f32; 32]; 18];

/// The analysis filter bank's and the transforms' tables, made once.
struct Tables {
    /// The window, h(n) negated in every other run of 64 taps, as the analysis folds them.
    window: [f32; 512],
    /// cos(pi/32 (k + 1/2) u) by u, then k: the 32-point matrix the folded taps go through.
    matrix: [[f32; 32]; 32],
    /// The long MDCT, cos(pi/72 (2t + 19)(2m + 1)) / 9, by t then m.
    long: [[f32; 18]; 36],
    /// The short MDCT, cos(pi/24 (2t + 7)(2m + 1)) / 3, by t then m.
    short: [[f32; 6]; 12],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut window = [0.0f32; 512];
        for (n, (w, &h)) in window.iter_mut().zip(SYNTHESIS_WINDOW.iter()).enumerate() {
            let sign = if (n / 64) % 2 == 1 { -1.0 } else { 1.0 };
            *w = (sign * f64::from(h) / 65536.0 * ANALYSIS_SCALE) as f32;
        }
        let mut matrix = [[0.0f32; 32]; 32];
        for (u, row) in matrix.iter_mut().enumerate() {
            for (k, c) in row.iter_mut().enumerate() {
                *c = (PI / 32.0 * (k as f64 + 0.5) * u as f64).cos() as f32;
            }
        }
        let mut long = [[0.0f32; 18]; 36];
        for (t, row) in long.iter_mut().enumerate() {
            for (m, c) in row.iter_mut().enumerate() {
                *c = ((PI / 72.0 * (2 * t + 19) as f64 * (2 * m + 1) as f64).cos() / 9.0) as f32;
            }
        }
        let mut short = [[0.0f32; 6]; 12];
        for (t, row) in short.iter_mut().enumerate() {
            for (m, c) in row.iter_mut().enumerate() {
                *c = ((PI / 24.0 * (2 * t + 7) as f64 * (2 * m + 1) as f64).cos() / 3.0) as f32;
            }
        }
        Tables {
            window,
            matrix,
            long,
            short,
        }
    })
}

/// What the analysis window is scaled by so the decoder's synthesis gives the input back: with
/// the measured window unscaled the two banks pass the signal 32 times over (32.001 by the round
/// trip in the tests), the 32 a cosine-modulated bank of 32 subbands gains.
const ANALYSIS_SCALE: f64 = 1.0 / 32.0;

/// Filters one granule: `pcm` holds the [`HISTORY`] samples before it and its 576 new ones,
/// and `out` gets its 18 slots of subband samples, odd subbands' odd slots negated as the
/// decoder negates them back.
pub(crate) fn analyse(pcm: &[f32], out: &mut Slots) {
    let t = tables();
    for (slot, s) in out.iter_mut().enumerate() {
        // The 512 samples the slot's window covers, newest last.
        let end = HISTORY + 32 * slot + 32;
        let Some(span) = pcm.get(end.saturating_sub(512)..end) else {
            *s = [0.0; 32];
            continue;
        };
        // The adjoint of the synthesis: y(i) = sum over j of z(i + 64 j), z(n) = h(n) x(oldest +
        // n), with every other run of 64 negated, as the cosine of n + 64 is the negated cosine of
        // n. (The window's mirror image isn't used: the taps where the cosine is always zero were
        // never measured and are 0, so the window isn't symmetric there.)
        let mut y = [0.0f32; 64];
        for (taps, samples) in t
            .window
            .as_chunks::<64>()
            .0
            .iter()
            .zip(span.as_chunks::<64>().0)
        {
            for (y, (w, x)) in y.iter_mut().zip(taps.iter().zip(samples)) {
                *y += w * x;
            }
        }
        // Folded onto u = i + 16 below 32: cos(pi/32 (k + 1/2) u) is zero at 32, and negated at
        // 64 - u and at u - 64.
        let mut v = [0.0f32; 32];
        for (i, &value) in y.iter().enumerate() {
            let u = i + 16;
            let (at, sign) = match u {
                ..32 => (u, 1.0),
                32 => continue,
                33..64 => (64 - u, -1.0),
                _ => (u - 64, -1.0),
            };
            if let Some(slot) = v.get_mut(at) {
                *slot += sign * value;
            }
        }
        let mut sub = [0.0f32; 32];
        for (&value, row) in v.iter().zip(&t.matrix) {
            for (o, c) in sub.iter_mut().zip(row) {
                *o += value * c;
            }
        }
        if slot % 2 == 1 {
            for o in sub.iter_mut().skip(1).step_by(2) {
                *o = -*o;
            }
        }
        *s = sub;
    }
}

/// The forward MDCT of one granule's subbands, from the granule before's slots and its own:
/// `long_window` the block type's 36-sample window (or `None` for three short windows), lines
/// in subband order (a short block's each subband's three windows of six, as the decoder
/// reorders them). Long blocks' alias butterflies are undone.
pub(crate) fn mdct(before: &Slots, now: &Slots, block_type: u8, out: &mut [f32; 576]) {
    let t = tables();
    let (long_windows, short_window) = windows();
    for (k, lines) in out.as_chunks_mut::<18>().0.iter_mut().enumerate() {
        let mut z = [0.0f32; 36];
        for (z, slot) in z.iter_mut().zip(before.iter().chain(now)) {
            *z = slot.get(k).copied().unwrap_or(0.0);
        }
        lines.fill(0.0);
        if block_type == 2 {
            for (w, part) in lines.as_chunks_mut::<6>().0.iter_mut().enumerate() {
                let span = z.get(6 + 6 * w..18 + 6 * w).unwrap_or_default();
                for ((x, w), row) in span.iter().zip(short_window).zip(&t.short) {
                    let v = x * w;
                    for (o, c) in part.iter_mut().zip(row) {
                        *o += v * c;
                    }
                }
            }
        } else {
            let window = long_windows
                .get(usize::from(block_type))
                .unwrap_or(&long_windows[0]);
            for ((x, w), row) in z.iter().zip(window).zip(&t.long) {
                let v = x * w;
                for (o, c) in lines.iter_mut().zip(row) {
                    *o += v * c;
                }
            }
        }
    }
    if block_type != 2 {
        unalias(out);
    }
}

/// Undoes the decoder's alias reduction, the inverse of each butterfly's rotation.
fn unalias(lines: &mut [f32; 576]) {
    let butterflies = butterflies();
    for edge in 1..32 {
        let (low, high) = lines.split_at_mut(18 * edge);
        let lower = low.iter_mut().rev().take(8);
        let upper = high.iter_mut().take(8);
        for ((a, b), &(cs, ca)) in lower.zip(upper).zip(butterflies) {
            let (x, y) = (*a, *b);
            *a = x * cs + y * ca;
            *b = y * cs - x * ca;
        }
    }
}

#[cfg(test)]
mod tests;
