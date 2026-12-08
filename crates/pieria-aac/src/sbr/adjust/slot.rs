//! One slot's adjustment: its subbands scaled, with noise or sinusoids added.

use std::ops::Range;

use crate::sbr::qmf::{Complex, SUBBANDS};
use crate::tables::SBR_NOISE;

/// A sinusoid's value at slot l of a frame in subband t, over its level: -(j (-1)^t)^l.
pub(super) fn turn(t: usize, l: usize) -> (f32, f32) {
    let s = if t.is_multiple_of(2) { 1.0 } else { -1.0 };
    match l % 4 {
        0 => (-1.0, 0.0),
        1 => (0.0, -s),
        2 => (1.0, 0.0),
        _ => (0.0, s),
    }
}

/// Adjusts one slot's subbands `range`: each scaled by its gain, then the noise table's values
/// from `index` on added times its noise level, or where it holds a sinusoid, its sinusoid
/// level turned by its `turns`.
pub(super) fn adjust(
    slot: &mut [Complex; SUBBANDS],
    range: Range<usize>,
    (gains, noise, sines): (&[f32; SUBBANDS], &[f32; SUBBANDS], &[f32; SUBBANDS]),
    index: usize,
    turns: &[[f32; 2]; SUBBANDS],
) {
    // The noise table wraps around once at most in a slot: the subbands before it wraps, then
    // those after, from its start.
    let table = SBR_NOISE.get(index..).unwrap_or_default();
    let split = (range.start + table.len()).min(range.end);
    for (part, table) in [
        (range.start..split, table),
        (split..range.end, &SBR_NOISE[..]),
    ] {
        let levels = (
            gains.get(part.clone()),
            noise.get(part.clone()),
            sines.get(part.clone()),
        );
        let (Some(x), (Some(g), Some(n), Some(s)), Some(turns)) =
            (slot.get_mut(part.clone()), levels, turns.get(part))
        else {
            continue;
        };
        adjust_run(x, (g, n, s), table, turns);
    }
}

/// [`adjust`] on subbands the noise table's values `table` reach without wrapping around.
#[inline(never)] // Inlined into the slot loop, the compiler stops vectorizing it.
fn adjust_run(
    x: &mut [Complex],
    (gains, noise, sines): (&[f32], &[f32], &[f32]),
    table: &[[f32; 2]],
    turns: &[[f32; 2]],
) {
    let levels = gains.iter().zip(noise).zip(sines);
    for ((x, ((&g, &n), &sine)), (&[nr, ni], &[tr, ti])) in
        x.iter_mut().zip(levels).zip(table.iter().zip(turns))
    {
        let (ar, ai) = if sine > 0.0 {
            (tr * sine, ti * sine)
        } else {
            (nr * n, ni * n)
        };
        (x.re, x.im) = (ar + x.re * g, ai + x.im * g);
    }
}
