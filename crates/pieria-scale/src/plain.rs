//! The filters in plain Rust: what processors without the vector code run, and what that is
//! checked against.

use crate::taps::Taps;

/// What the weights of a filter down add up to.
pub(crate) const ONE: i32 = 1 << 14;

/// The bits a row filtered down drops, from 8 bits a sample and from 10: 14 are left.
pub(crate) const DOWN: [i32; 2] = [8, 10];

/// The bits a filter across drops, and a [`Mix`], for samples of 8 bits.
pub(crate) const ACROSS: i32 = 20;

/// The bits a filter across drops for samples of 14.
pub(crate) const SAMPLE: i32 = 14;

/// A sum of three samples, each times its own weight, that makes one of 8 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mix {
    pub(crate) by: [i16; 3],
    /// Added before the last shift.
    pub(crate) bias: i32,
}

/// The sample at `x` of a row at 8 bits, or `deep`, at 10 in the high bits of 16.
fn sample(row: &[u8], x: usize, deep: bool) -> i32 {
    let byte = |at: usize| row.get(at).copied().map_or(0, i32::from);
    match deep {
        false => byte(x),
        true => (byte(2 * x) | byte(2 * x + 1) << 8) >> 6,
    }
}

/// Filters `rows` down into `out`, from its sample at `start` on, each row counting for its
/// weight.
pub(crate) fn down(start: usize, rows: &[&[u8]], weights: &[i16], deep: bool, out: &mut [i16]) {
    let shift = if deep { DOWN[1] } else { DOWN[0] };
    for (x, out) in out.iter_mut().enumerate().skip(start) {
        let taps = rows.iter().zip(weights);
        let sum: i32 = taps.map(|(r, &w)| sample(r, x, deep) * i32::from(w)).sum();
        *out = ((sum + (1 << (shift - 1))) >> shift) as i16;
    }
}

/// Filters `row`, padded, across into `out` with `taps`, from its sample at `start` on.
pub(crate) fn across(start: usize, row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    for (out, sum) in out.iter_mut().skip(start).zip(sums(start, row, taps)) {
        *out = ((sum + bias) >> ACROSS).clamp(0, 255) as u8;
    }
}

/// As [`across`] with weights that add up to [`ONE`], the samples put out with their 14 bits.
pub(crate) fn across_deep(start: usize, row: &[i16], taps: &Taps, out: &mut [i16]) {
    for (out, sum) in out.iter_mut().skip(start).zip(sums(start, row, taps)) {
        *out = ((sum + ONE / 2) >> SAMPLE) as i16;
    }
}

/// What the taps of each output sample from `start` on add up to.
fn sums(start: usize, row: &[i16], taps: &Taps) -> impl Iterator<Item = i32> {
    taps.padded().skip(start).map(|(first, weights)| {
        let samples = row.get(first..).unwrap_or_default().iter().zip(weights);
        samples.map(|(&s, &w)| i32::from(s) * i32::from(w)).sum()
    })
}

/// Puts what `by` makes of each three samples of `rows` in `out`, from its sample at `start` on.
pub(crate) fn mix(start: usize, rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    let [a, b, c] = rows;
    let samples = a.iter().zip(b).zip(c).skip(start);
    for (out, ((&a, &b), &c)) in out.iter_mut().skip(start).zip(samples) {
        let of = [a, b, c].into_iter().zip(by.by);
        let sum: i32 = of.map(|(s, w)| i32::from(s) * i32::from(w)).sum();
        *out = ((sum + by.bias) >> ACROSS).clamp(0, 255) as u8;
    }
}
