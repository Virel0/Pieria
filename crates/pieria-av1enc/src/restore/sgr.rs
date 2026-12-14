//! The self guided filter (7.17.2, 7.17.3), and the encoder's estimate of a unit's projection.
//!
//! The specification leaves the set and the projection coefficients to the encoder. For a set,
//! the box filters' outputs are computed exactly, and the weights solved by least squares as
//! those whose projection lies nearest the source, then rounded and held to the ranges
//! `Sgrproj_Xqd_Min` and `Sgrproj_Xqd_Max` allow.

use super::{BORDER, Piece, round2};
use crate::plane::Plane;
use crate::tables::{SGR_PARAMS, SGRPROJ_XQD_MAX, SGRPROJ_XQD_MIN};

/// `SGRPROJ_RST_BITS`.
const RST_BITS: u32 = 4;
/// `SGRPROJ_PRJ_BITS`.
const PRJ_BITS: u32 = 7;
/// `SGRPROJ_MTABLE_BITS`.
const MTABLE_BITS: u32 = 20;
/// `SGRPROJ_RECIP_BITS`.
const RECIP_BITS: u32 = 12;
/// `SGRPROJ_SGR_BITS`.
const SGR_BITS: u32 = 8;

/// `Sgr_Params[ set ]`: the first pass's radius and scale, then the second's.
pub(crate) fn params(set: usize) -> [i32; 4] {
    std::array::from_fn(|i| SGR_PARAMS.get(set * 4 + i).copied().unwrap_or(0))
}

/// Sums and sums of squares of a piece's source samples, as integral images over the piece
/// and [`BORDER`] samples around it, for the box sums of 7.17.3.
pub(crate) struct Boxes {
    width: usize,
    sums: Vec<i64>,
    squares: Vec<i64>,
}

impl Boxes {
    /// The integral images of `piece`.
    pub(crate) fn new(piece: &Piece) -> Self {
        let (w, h) = piece.size();
        let (width, height) = (w + 2 * BORDER + 1, h + 2 * BORDER + 1);
        let mut sums = vec![0i64; width * height];
        let mut squares = vec![0i64; width * height];
        for y in 1..height {
            let (mut row, mut row2) = (0i64, 0i64);
            for x in 1..width {
                let s = i64::from(piece.at(
                    x as isize - 1 - BORDER as isize,
                    y as isize - 1 - BORDER as isize,
                ));
                row += s;
                row2 += s * s;
                let above = (y - 1) * width + x;
                let (a, a2) = (
                    sums.get(above).copied().unwrap_or(0),
                    squares.get(above).copied().unwrap_or(0),
                );
                if let (Some(d), Some(d2)) =
                    (sums.get_mut(y * width + x), squares.get_mut(y * width + x))
                {
                    *d = a + row;
                    *d2 = a2 + row2;
                }
            }
        }
        Self {
            width,
            sums,
            squares,
        }
    }

    /// The sum and the sum of squares over the square of radius `r` around `j`, `i`.
    fn around(&self, j: isize, i: isize, r: isize) -> (i64, i64) {
        let b = BORDER as isize;
        let (x0, x1) = ((j - r + b) as usize, (j + r + b + 1) as usize);
        let (y0, y1) = ((i - r + b) as usize, (i + r + b + 1) as usize);
        let at = |v: &[i64], x: usize, y: usize| v.get(y * self.width + x).copied().unwrap_or(0);
        let rect = |v: &[i64]| at(v, x1, y1) - at(v, x0, y1) - at(v, x1, y0) + at(v, x0, y0);
        (rect(&self.sums), rect(&self.squares))
    }
}

/// The box filter process (7.17.3) over `piece`, of radius `r` and scale `eps`, for `pass`:
/// the output `F` by rows.
pub(crate) fn box_filter(
    piece: &Piece,
    boxes: &Boxes,
    (r, eps): (i32, i32),
    pass: usize,
    bit_depth: u8,
) -> Vec<i32> {
    let (w, h) = piece.size();
    let bd = u32::from(bit_depth);
    let n = i64::from((2 * r + 1) * (2 * r + 1));
    let n2e = n * n * i64::from(eps);
    let s = ((1i64 << MTABLE_BITS) + n2e / 2) / n2e;
    let one_over_n = ((1i64 << RECIP_BITS) + n / 2) / n;
    // A and B for rows and columns from -1 to the piece's size, by rows.
    let (aw, ah) = (w + 2, h + 2);
    let mut a_table = vec![0i64; aw * ah];
    let mut b_table = vec![0i64; aw * ah];
    for i in 0..ah {
        let row = i as isize - 1;
        // The first pass reads only odd rows of A and B.
        if pass == 0 && row & 1 == 0 {
            continue;
        }
        for j in 0..aw {
            let (b, a) = boxes.around(j as isize - 1, row, r as isize);
            let a = if bd > 8 { round2(a, 2 * (bd - 8)) } else { a };
            let d = if bd > 8 { round2(b, bd - 8) } else { b };
            let p = (a * n - d * d).max(0);
            let z = round2(p * s, MTABLE_BITS);
            let a2 = if z >= 255 {
                256
            } else if z == 0 {
                1
            } else {
                ((z << SGR_BITS) + z / 2) / (z + 1)
            };
            let b2 = ((1 << SGR_BITS) - a2) * b * one_over_n;
            if let (Some(at), Some(bt)) = (a_table.get_mut(i * aw + j), b_table.get_mut(i * aw + j))
            {
                *at = a2;
                *bt = round2(b2, RECIP_BITS);
            }
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for i in 0..h {
        let shift = if pass == 0 && i & 1 == 1 { 4 } else { 5 };
        for j in 0..w {
            let (mut a, mut b) = (0i64, 0i64);
            for dy in 0..3usize {
                for dx in 0..3usize {
                    let weight = if pass == 0 {
                        if (i + dy + 1) & 1 == 1 {
                            if dx == 1 { 6 } else { 5 }
                        } else {
                            0
                        }
                    } else if dx == 1 || dy == 1 {
                        4
                    } else {
                        3
                    };
                    let k = (i + dy) * aw + j + dx;
                    a += weight * a_table.get(k).copied().unwrap_or(0);
                    b += weight * b_table.get(k).copied().unwrap_or(0);
                }
            }
            let v = a * i64::from(piece.at(j as isize, i as isize)) + b;
            out.push(round2(v, SGR_BITS + shift - RST_BITS) as i32);
        }
    }
    out
}

/// The self guided filter process (7.17.2) over `piece`, of `set` and `xqd`: its samples by
/// rows.
pub(crate) fn filter(piece: &Piece, set: usize, xqd: [i32; 2], bit_depth: u8) -> Vec<i32> {
    let boxes = Boxes::new(piece);
    let [r0, e0, r1, e1] = params(set);
    let f0 = (r0 > 0).then(|| box_filter(piece, &boxes, (r0, e0), 0, bit_depth));
    let f1 = (r1 > 0).then(|| box_filter(piece, &boxes, (r1, e1), 1, bit_depth));
    project(piece, f0.as_deref(), f1.as_deref(), xqd, bit_depth)
}

/// The projection of 7.17.2: the piece's CDEF samples and the box filters' outputs `f0` and
/// `f1` (none for a pass of radius 0) weighed by `xqd`.
pub(crate) fn project(
    piece: &Piece,
    f0: Option<&[i32]>,
    f1: Option<&[i32]>,
    xqd: [i32; 2],
    bit_depth: u8,
) -> Vec<i32> {
    let (w, h) = piece.size();
    let [w0, w1] = xqd.map(i64::from);
    let w2 = (1 << PRJ_BITS) - w0 - w1;
    let max = (1i64 << bit_depth) - 1;
    let mut out = Vec::with_capacity(w * h);
    for i in 0..h {
        for j in 0..w {
            let k = i * w + j;
            let u = i64::from(piece.at(j as isize, i as isize)) << RST_BITS;
            let flt =
                |f: Option<&[i32]>| f.map_or(u, |f| i64::from(f.get(k).copied().unwrap_or(0)));
            let v = w1 * u + w0 * flt(f0) + w2 * flt(f1);
            out.push(round2(v, RST_BITS + PRJ_BITS).clamp(0, max) as i32);
        }
    }
    out
}

/// The `xqd` whose projection of `f0` and `f1` (each for every piece of a unit, by pieces)
/// lies nearest `source` by least squares, rounded and held to its ranges.
pub(crate) fn solve(
    pieces: &[Piece],
    f0: Option<&[Vec<i32>]>,
    f1: Option<&[Vec<i32>]>,
    source: &Plane,
) -> [i32; 2] {
    // Least squares for the weights of f0 - u and f1 - u against the source less u, all in
    // units of 1 / 2^RST_BITS of a sample.
    let (mut m00, mut m01, mut m11, mut b0, mut b1) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
    for (p, piece) in pieces.iter().enumerate() {
        let (w, h) = piece.size();
        for i in 0..h {
            for j in 0..w {
                let k = i * w + j;
                let u = f64::from(piece.at(j as isize, i as isize) << RST_BITS);
                let g = |f: Option<&[Vec<i32>]>| {
                    f.and_then(|f| f.get(p))
                        .and_then(|f| f.get(k))
                        .map_or(0.0, |&v| f64::from(v) - u)
                };
                let (g0, g1) = (g(f0), g(f1));
                let e = f64::from(source.at(piece.x0 + j, piece.y0 + i) << RST_BITS) - u;
                m00 += g0 * g0;
                m01 += g0 * g1;
                m11 += g1 * g1;
                b0 += g0 * e;
                b1 += g1 * e;
            }
        }
    }
    let scale = 1i32 << PRJ_BITS;
    let (w0, w2) = match (f0.is_some(), f1.is_some()) {
        (true, true) => {
            let ridge = m00.max(m11) * 1e-6;
            let det = (m00 + ridge) * (m11 + ridge) - m01 * m01;
            if det.abs() <= f64::MIN_POSITIVE {
                (0.0, 0.0)
            } else {
                (
                    (b0 * (m11 + ridge) - m01 * b1) / det,
                    ((m00 + ridge) * b1 - m01 * b0) / det,
                )
            }
        }
        (true, false) if m00 > 0.0 => (b0 / m00, 0.0),
        (false, true) if m11 > 0.0 => (0.0, b1 / m11),
        _ => (0.0, 0.0),
    };
    let (lo0, hi0) = (SGRPROJ_XQD_MIN[0], SGRPROJ_XQD_MAX[0]);
    let (lo1, hi1) = (SGRPROJ_XQD_MIN[1], SGRPROJ_XQD_MAX[1]);
    let x0 = if f0.is_some() {
        ((w0 * f64::from(scale)).round() as i32).clamp(lo0, hi0)
    } else {
        0
    };
    let x1 = if f1.is_some() {
        (scale - x0 - (w2 * f64::from(scale)).round() as i32).clamp(lo1, hi1)
    } else {
        (scale - x0).clamp(lo1, hi1)
    };
    [x0, x1]
}
