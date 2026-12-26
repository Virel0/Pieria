//! The filters in plain Rust: what processors without the vector code run, and what that is
//! checked against.

use crate::taps::Taps;
use crate::tone::{Lanes, Light, Luminance, PLACE, Sdr, TOP};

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

/// Puts the places `by` makes of samples in `out`.
pub(crate) fn places(samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    let [a, b, c] = samples;
    let [by_a, by_b, by_c] = by.by.map(i32::from);
    for (((out, &a), &b), &c) in out.iter_mut().zip(a).zip(b).zip(c) {
        let sum = i32::from(a) * by_a + i32::from(b) * by_b + i32::from(c) * by_c;
        *out = ((sum + by.bias) >> PLACE).clamp(0, TOP) as u16;
    }
}

/// Puts the luminance of light, and its places among the factors, in `out`.
pub(crate) fn luminance(
    [r, g, b]: &[Lanes<f32>; 3],
    light: &Light,
    (out, places): (&mut Lanes<f32>, &mut Lanes<u16>),
) {
    let [of_r, of_g, of_b] = light.luminance;
    let rgb = r.iter().zip(g).zip(b);
    for ((out, place), ((&r, &g), &b)) in out.iter_mut().zip(places).zip(rgb) {
        *out = of_r * r + of_g * g + of_b * b;
        *place = Luminance::place(*out);
    }
}

/// The least a colour's room is divided by.
pub(crate) const LEAST: f32 = 1.0 / (1u64 << 40) as f32;

/// Puts the places among the signals of light of `luminance`, times what the line beside it says, as
/// BT.709's red, green and blue in `out`: those outside of 0 to 1 brought towards the grey of their luminance as
/// far as it takes.
pub(crate) fn sdr(
    [r, g, b]: &[Lanes<f32>; 3],
    (luminance, [starts, rises]): (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    [out_r, out_g, out_b]: &mut [Lanes<u16>; 3],
) {
    let larger = |a: f32, b: f32| if a > b { a } else { b };
    let smaller = |a: f32, b: f32| if a < b { a } else { b };
    let lines = starts.iter().zip(rises);
    let given = r.iter().zip(g).zip(b).zip(luminance.iter().zip(lines));
    let out = out_r.iter_mut().zip(out_g).zip(out_b);
    for (((out_r, out_g), out_b), (((&r, &g), &b), (&luminance, (&start, &rise)))) in out.zip(given)
    {
        let factor = start + rise * luminance;
        let y = smaller(luminance * factor, 1.0);
        let (red, blue) = (r - g, b - g);
        let [r, g, b] = light
            .apart
            .map(|[by_red, by_blue]| (by_red * red + by_blue * blue) * factor);
        let above = larger(larger(r, g), b);
        let below = 0.0 - smaller(smaller(r, g), b);
        let room = 1.0 - y;
        let keep = smaller(
            room / larger(larger(above, room), LEAST),
            y / larger(larger(below, y), LEAST),
        );
        *out_r = Sdr::place(y + keep * r);
        *out_g = Sdr::place(y + keep * g);
        *out_b = Sdr::place(y + keep * b);
    }
}
