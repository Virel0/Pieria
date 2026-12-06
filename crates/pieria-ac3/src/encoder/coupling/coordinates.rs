//! Coupling coordinates as sent (ETSI TS 102 366, 4.4.3.15 to 4.4.3.17 and 6.4.3): per channel
//! a master of 0 to 3, which scales all its coordinates by 2^(−3·master), then per band a 4-bit
//! exponent and mantissa. Below exponent 15 the mantissa is the four bits after a leading 1,
//! `(16 + m)/32`; at 15 it is `m/16`, for the smallest values.

use crate::state::SUB_BANDS;

/// The largest factor a coordinate gives: `(16 + 15)/32` times 6.4.3's 8.
const LARGEST: f32 = 7.75;

/// One channel's coordinates: `mstrcplco`, then `cplcoexp` and `cplcomant` of each band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Coordinates {
    pub(crate) master: u8,
    pub(crate) codes: [(u8, u8); SUB_BANDS],
}

/// The codes of the first `bands` of `values`, each the factor a decoder multiplies the coupling
/// channel by (6.4.3's factor of 8 included), held to what the codes reach. The master is the
/// largest that leaves the largest value's exponent at 0 or more, so small values keep their
/// precision; each mantissa is rounded to the nearest.
pub(crate) fn quantize(values: &[f32; SUB_BANDS], bands: usize) -> Coordinates {
    // The doublings that bring a factor, once divided by 8, into [0.5, 1).
    let exponent = |v: f32| -> i32 {
        let biased = ((v / 8.0).to_bits() >> 23) as i32;
        (126 - biased).max(0)
    };
    let values = values.map(|v| v.min(LARGEST));
    let largest = values.iter().take(bands).fold(0f32, |m, &v| m.max(v));
    let master = if largest > 0.0 {
        (exponent(largest) / 3).min(3)
    } else {
        0
    };
    let mut out = Coordinates {
        master: master as u8,
        codes: [(15, 0); SUB_BANDS],
    };
    for (code, &v) in out.codes.iter_mut().zip(&values).take(bands) {
        if v <= 0.0 {
            continue;
        }
        let e = exponent(v) - 3 * master;
        let scaled = v / 8.0 * 2f32.powi(e.min(15) + 3 * master);
        *code = if e >= 15 {
            (15, (scaled * 16.0 + 0.5).min(15.0) as u8)
        } else {
            // From [0.5, 1): the four bits after the leading 1, rounded; rounding up to 1 moves
            // to the exponent below.
            match ((scaled * 32.0 - 16.0 + 0.5).max(0.0) as u32, e) {
                (16.., 1..) => ((e - 1) as u8, 0),
                (16.., _) => (0, 15),
                (m, _) => (e as u8, m as u8),
            }
        };
    }
    out
}

/// The factor a decoder takes from `c` in `band`, as 6.4.3 gives it, its factor of 8 in.
#[cfg(test)]
pub(crate) fn factor(c: &Coordinates, band: usize) -> f32 {
    let (exponent, mantissa) = c.codes.get(band).copied().unwrap_or((15, 0));
    let value = if exponent == 15 {
        f32::from(mantissa) / 16.0
    } else {
        (f32::from(mantissa) + 16.0) / 32.0
    };
    value * 2f32.powi(3 - i32::from(exponent) - 3 * i32::from(c.master))
}
