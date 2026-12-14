//! The Wiener filter (7.17.4, 7.17.5), and the encoder's estimate of a unit's coefficients.
//!
//! The specification leaves the coefficients to the encoder. They are estimated as the
//! separable symmetric filter, of unit gain, that brings the unit nearest its source by squared
//! error, ignoring the filter's rounding: starting from no filtering, the horizontal filter is
//! solved by least squares with the vertical one fixed, then the vertical one with the
//! horizontal one fixed, four times over. The result is rounded to the coefficients' 1/128
//! steps and held to the ranges `Wiener_Taps_Min` and `Wiener_Taps_Max` allow; chroma's outer
//! taps are 0.

use super::{Piece, round2};
use crate::plane::Plane;
use crate::tables::{WIENER_TAPS_MAX, WIENER_TAPS_MIN};

/// `InterRound0` without compound prediction, at 8 and 10 bits (7.11.3.2).
const ROUND0: u32 = 3;
/// `InterRound1` without compound prediction, at 8 and 10 bits.
const ROUND1: u32 = 11;
/// `FILTER_BITS`.
const FILTER_BITS: u32 = 7;
/// How many times each direction is solved.
#[cfg(test)]
const ROUNDS: usize = 4;

/// The Wiener coefficient process (7.17.5): the seven taps of the three coded coefficients.
pub(crate) fn taps(c: [i32; 3]) -> [i32; 7] {
    let [c0, c1, c2] = c;
    [c0, c1, c2, 128 - 2 * (c0 + c1 + c2), c2, c1, c0]
}

/// The Wiener filter process (7.17.4) over `piece`, with `coeffs` the vertical filter's
/// coefficients then the horizontal one's: its samples by rows.
pub(crate) fn filter(piece: &Piece, coeffs: [[i32; 3]; 2], bit_depth: u8) -> Vec<i32> {
    let [vertical, horizontal] = coeffs.map(taps);
    let (w, h) = piece.size();
    let bd = u32::from(bit_depth);
    let offset = 1i64 << (bd + FILTER_BITS - ROUND0 - 1);
    let limit = (1i64 << (bd + 1 + FILTER_BITS - ROUND0)) - 1;
    let mut intermediate = Vec::with_capacity((h + 6) * w);
    for r in 0..h + 6 {
        for c in 0..w {
            let s: i64 = horizontal
                .iter()
                .zip(-3isize..)
                .map(|(&k, t)| i64::from(k) * i64::from(piece.at(c as isize + t, r as isize - 3)))
                .sum();
            intermediate.push(round2(s, ROUND0).clamp(-offset, limit - offset));
        }
    }
    let max = (1i64 << bd) - 1;
    let mut out = Vec::with_capacity(w * h);
    for r in 0..h {
        for c in 0..w {
            let s: i64 = vertical
                .iter()
                .enumerate()
                .map(|(t, &k)| {
                    i64::from(k) * intermediate.get((r + t) * w + c).copied().unwrap_or(0)
                })
                .sum();
            out.push(round2(s, ROUND1).clamp(0, max) as i32);
        }
    }
    out
}

/// The coefficients, vertical then horizontal, that bring the unit made of `pieces` nearest
/// `source`; for chroma (`chroma`), with the outer coefficient 0.
#[cfg(test)]
pub(crate) fn estimate(pieces: &[Piece], source: &Plane, chroma: bool) -> [[i32; 3]; 2] {
    estimate_in(pieces, source, chroma, ROUNDS)
}

/// [`estimate`] with the horizontal and vertical taps solved in turn `rounds` times.
pub(crate) fn estimate_in(
    pieces: &[Piece],
    source: &Plane,
    chroma: bool,
    rounds: usize,
) -> [[i32; 3]; 2] {
    let identity = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let (mut vertical, mut horizontal) = (identity, identity);
    for _ in 0..rounds {
        if let Some(h) = solve(pieces, source, &vertical, true, chroma) {
            horizontal = h;
        }
        if let Some(v) = solve(pieces, source, &horizontal, false, chroma) {
            vertical = v;
        }
    }
    [quantize(&vertical, chroma), quantize(&horizontal, chroma)]
}

/// The taps of the coded coefficients `x`, in units of the whole gain.
fn symmetric(x: [f64; 3]) -> [f64; 7] {
    let [a, b, c] = x;
    [a, b, c, 1.0 - 2.0 * (a + b + c), c, b, a]
}

/// The coded coefficients nearest `t`'s outer three taps, within their ranges.
fn quantize(t: &[f64; 7], chroma: bool) -> [i32; 3] {
    std::array::from_fn(|j| {
        if chroma && j == 0 {
            return 0;
        }
        let v = (t.get(j).copied().unwrap_or(0.0) * 128.0).round() as i32;
        let lo = WIENER_TAPS_MIN.get(j).copied().unwrap_or(0);
        let hi = WIENER_TAPS_MAX.get(j).copied().unwrap_or(0);
        v.clamp(lo, hi)
    })
}

/// The least-squares taps of one direction (horizontal if `across`) with the other's `fixed`.
fn solve(
    pieces: &[Piece],
    source: &Plane,
    fixed: &[f64; 7],
    across: bool,
    chroma: bool,
) -> Option<[f64; 7]> {
    let mut m = [[0.0f64; 3]; 3];
    let mut b = [0.0f64; 3];
    for piece in pieces {
        let (w, h) = piece.size();
        // The fixed filter run along its own direction, over the piece and 3 samples past
        // it along the other.
        let (ew, eh) = if across { (w + 6, h) } else { (w, h + 6) };
        let mut pre = Vec::with_capacity(ew * eh);
        for r in 0..eh {
            for c in 0..ew {
                let (x, y) = if across {
                    (c as isize - 3, r as isize)
                } else {
                    (c as isize, r as isize - 3)
                };
                let v: f64 = fixed
                    .iter()
                    .zip(-3isize..)
                    .map(|(&k, t)| {
                        let s = if across {
                            piece.at(x, y + t)
                        } else {
                            piece.at(x + t, y)
                        };
                        k * f64::from(s)
                    })
                    .sum();
                pre.push(v);
            }
        }
        let z = |r: usize, c: usize, d: isize| -> f64 {
            let (r, c) = if across {
                (r, (c as isize + 3 + d) as usize)
            } else {
                ((r as isize + 3 + d) as usize, c)
            };
            pre.get(r * ew + c).copied().unwrap_or(0.0)
        };
        for r in 0..h {
            for c in 0..w {
                let centre = z(r, c, 0);
                let d: [f64; 3] = std::array::from_fn(|j| {
                    z(r, c, j as isize - 3) + z(r, c, 3 - j as isize) - 2.0 * centre
                });
                let target = f64::from(source.at(piece.x0 + c, piece.y0 + r)) - centre;
                for (j, row) in m.iter_mut().enumerate() {
                    let dj = d.get(j).copied().unwrap_or(0.0);
                    for (k, cell) in row.iter_mut().enumerate() {
                        *cell += dj * d.get(k).copied().unwrap_or(0.0);
                    }
                    if let Some(bj) = b.get_mut(j) {
                        *bj += dj * target;
                    }
                }
            }
        }
    }
    let first = usize::from(chroma);
    let x = gauss(&m, &b, first)?;
    Some(symmetric(x))
}

/// Solves `m · x = b` for the unknowns from `first` (0 or 1) on, the others 0, by Cramer's
/// rule with a slight ridge; none if the system is singular.
fn gauss(m: &[[f64; 3]; 3], b: &[f64; 3], first: usize) -> Option<[f64; 3]> {
    let [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]] = *m;
    let [b0, b1, b2] = *b;
    let scale = if first == 0 {
        m00.max(m11).max(m22)
    } else {
        m11.max(m22)
    };
    if scale <= 0.0 {
        return None;
    }
    let ridge = scale * 1e-6;
    let (m00, m11, m22) = (m00 + ridge, m11 + ridge, m22 + ridge);
    if first == 0 {
        let det3 = |c0: [f64; 3], c1: [f64; 3], c2: [f64; 3]| {
            c0[0] * (c1[1] * c2[2] - c2[1] * c1[2]) - c1[0] * (c0[1] * c2[2] - c2[1] * c0[2])
                + c2[0] * (c0[1] * c1[2] - c1[1] * c0[2])
        };
        let (k0, k1, k2, rhs) = (
            [m00, m10, m20],
            [m01, m11, m21],
            [m02, m12, m22],
            [b0, b1, b2],
        );
        let det = det3(k0, k1, k2);
        if det.abs() < 1e-12 * scale * scale * scale {
            return None;
        }
        Some([
            det3(rhs, k1, k2) / det,
            det3(k0, rhs, k2) / det,
            det3(k0, k1, rhs) / det,
        ])
    } else {
        let det = m11 * m22 - m12 * m21;
        if det.abs() < 1e-12 * scale * scale {
            return None;
        }
        Some([
            0.0,
            (b1 * m22 - m12 * b2) / det,
            (m11 * b2 - b1 * m21) / det,
        ])
    }
}
