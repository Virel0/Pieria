//! Intra prediction (7.11.2) without filter intra, the intra edge filter or upsampling, which
//! the sequence header turns off: the edges a block is predicted from, and the DC, directional,
//! smooth and Paeth predictors.

use crate::plane::Plane;
use crate::tables::{
    DR_INTRA_DERIVATIVE, MODE_TO_ANGLE, SM_WEIGHTS_4, SM_WEIGHTS_8, SM_WEIGHTS_16, SM_WEIGHTS_32,
    mode,
};

/// The most samples an edge holds: `w + h` of a 32 × 32 block, with room to spare.
const EDGE: usize = 130;

/// Where a transform block lies and which of its neighbours are decoded (7.11.2's inputs).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    /// The top left sample.
    pub(crate) x: usize,
    /// The top left sample's row.
    pub(crate) y: usize,
    /// Log2 of the width and height in samples.
    pub(crate) log2: u32,
    /// `haveLeft`.
    pub(crate) left: bool,
    /// `haveAbove`.
    pub(crate) above: bool,
    /// `haveAboveRight`.
    pub(crate) above_right: bool,
    /// `haveBelowLeft`.
    pub(crate) below_left: bool,
    /// `maxX` and `maxY`: the last column and row of the plane's 4 × 4 grid.
    pub(crate) max_x: usize,
    /// See `max_x`.
    pub(crate) max_y: usize,
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
}

/// `AboveRow` and `LeftCol`, each from index -1 (stored at 0).
#[derive(Debug, Clone)]
pub(crate) struct Edges {
    above: [i32; EDGE],
    left: [i32; EDGE],
}

impl Edges {
    /// `AboveRow[ i ]`.
    fn above(&self, i: i64) -> i32 {
        usize::try_from(i + 1)
            .ok()
            .and_then(|i| self.above.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// `LeftCol[ i ]`.
    fn left(&self, i: i64) -> i32 {
        usize::try_from(i + 1)
            .ok()
            .and_then(|i| self.left.get(i))
            .copied()
            .unwrap_or(0)
    }
}

/// The edges of 7.11.2 for a block at `place` of `frame`.
pub(crate) fn edges(frame: &Plane, place: &Place) -> Edges {
    let (x, y) = (place.x, place.y);
    let w = 1usize << place.log2;
    let h = w;
    let mid = 1i32 << (place.bit_depth - 1);
    let mut e = Edges {
        above: [0; EDGE],
        left: [0; EDGE],
    };
    let count = w + h;
    for i in 0..count {
        let a = if !place.above && place.left {
            frame.at(x - 1, y)
        } else if !place.above {
            mid - 1
        } else {
            let limit = place
                .max_x
                .min(x + if place.above_right { 2 * w } else { w } - 1);
            frame.at(limit.min(x + i), y - 1)
        };
        let l = if !place.left && place.above {
            frame.at(x, y - 1)
        } else if !place.left {
            mid + 1
        } else {
            let limit = place
                .max_y
                .min(y + if place.below_left { 2 * h } else { h } - 1);
            frame.at(x - 1, limit.min(y + i))
        };
        if let (Some(ea), Some(el)) = (e.above.get_mut(i + 1), e.left.get_mut(i + 1)) {
            (*ea, *el) = (a, l);
        }
    }
    let corner = match (place.above, place.left) {
        (true, true) => frame.at(x - 1, y - 1),
        (true, false) => frame.at(x, y - 1),
        (false, true) => frame.at(x - 1, y),
        (false, false) => mid,
    };
    e.above[0] = corner;
    e.left[0] = corner;
    e
}

/// Predicts a square block `1 << log2` wide with `mode` and `angle_delta` (for the
/// directional modes, -3 to 3) into `out`, by rows.
pub(crate) fn predict(e: &Edges, place: &Place, mode: u8, angle_delta: i32, out: &mut [u16]) {
    let w = 1usize << place.log2;
    if mode::directional(mode) {
        let angle = i32::from(MODE_TO_ANGLE.get(usize::from(mode)).copied().unwrap_or(0));
        directional(e, w, angle + 3 * angle_delta, out);
    } else if matches!(mode, mode::SMOOTH | mode::SMOOTH_V | mode::SMOOTH_H) {
        smooth(e, place.log2, mode, out);
    } else if mode == mode::DC {
        dc(e, place, out);
    } else {
        paeth(e, w, out);
    }
}

/// The directional process (7.11.2.4) with neither edge upsampled.
fn directional(e: &Edges, w: usize, angle: i32, out: &mut [u16]) {
    let h = w;
    let derivative = |i: i32| i64::from(DR_INTRA_DERIVATIVE.get(i as usize).copied().unwrap_or(0));
    for (i, line) in out.chunks_mut(w).enumerate().take(h) {
        let i = i as i64;
        for (j, p) in line.iter_mut().enumerate() {
            let j = j as i64;
            let v = if angle < 90 {
                let dx = derivative(angle);
                let idx = (i + 1) * dx;
                let base = (idx >> 6) + j;
                let shift = (idx >> 1) & 0x1f;
                let max_base = (w + h - 1) as i64;
                if base < max_base {
                    blend(e.above(base), e.above(base + 1), shift)
                } else {
                    e.above(max_base)
                }
            } else if angle > 90 && angle < 180 {
                let dx = derivative(180 - angle);
                let dy = derivative(angle - 90);
                let idx = (j << 6) - (i + 1) * dx;
                let base = idx >> 6;
                if base >= -1 {
                    blend(e.above(base), e.above(base + 1), (idx >> 1) & 0x1f)
                } else {
                    let idx = (i << 6) - (j + 1) * dy;
                    blend(e.left(idx >> 6), e.left((idx >> 6) + 1), (idx >> 1) & 0x1f)
                }
            } else if angle > 180 {
                let dy = derivative(270 - angle);
                let idx = (j + 1) * dy;
                let base = (idx >> 6) + i;
                blend(e.left(base), e.left(base + 1), (idx >> 1) & 0x1f)
            } else if angle == 90 {
                e.above(j)
            } else {
                e.left(i)
            };
            *p = v as u16;
        }
    }
}

/// `Round2( a * ( 32 - shift ) + b * shift, 5 )`.
fn blend(a: i32, b: i32, shift: i64) -> i32 {
    let shift = shift as i32;
    (a * (32 - shift) + b * shift + 16) >> 5
}

/// The DC process (7.11.2.5).
fn dc(e: &Edges, place: &Place, out: &mut [u16]) {
    let w = 1i64 << place.log2;
    let sum = |f: &dyn Fn(i64) -> i32| (0..w).map(|k| i64::from(f(k))).sum::<i64>();
    let max = (1i64 << place.bit_depth) - 1;
    let value = match (place.left, place.above) {
        (true, true) => {
            let s = sum(&|k| e.left(k)) + sum(&|k| e.above(k));
            (s + w) / (2 * w)
        }
        (true, false) => ((sum(&|k| e.left(k)) + (w >> 1)) >> place.log2).clamp(0, max),
        (false, true) => ((sum(&|k| e.above(k)) + (w >> 1)) >> place.log2).clamp(0, max),
        (false, false) => 1 << (place.bit_depth - 1),
    };
    out.iter_mut()
        .take((w * w) as usize)
        .for_each(|p| *p = value as u16);
}

/// The smooth processes (7.11.2.6).
fn smooth(e: &Edges, log2: u32, mode: u8, out: &mut [u16]) {
    crate::simd::wider(
        #[inline(always)]
        || match log2 {
            2 => smooth_of::<4>(e, &SM_WEIGHTS_4, mode, out),
            3 => smooth_of::<8>(e, &SM_WEIGHTS_8, mode, out),
            4 => smooth_of::<16>(e, &SM_WEIGHTS_16, mode, out),
            _ => smooth_of::<32>(e, &SM_WEIGHTS_32, mode, out),
        },
    );
}

/// [`smooth`] for a block `N` wide, a row at a time, for the compiler to work out several
/// samples at once.
#[inline(always)]
fn smooth_of<const N: usize>(e: &Edges, weights: &[u16; N], mode: u8, out: &mut [u16]) {
    let edge = |of: &[i32; EDGE]| -> [i32; N] {
        std::array::from_fn(|k| of.get(k + 1).copied().unwrap_or(0))
    };
    let (above, left) = (edge(&e.above), edge(&e.left));
    let weights = weights.map(i32::from);
    let last = N as i64 - 1;
    // What the last sample of the other edge adds to each column.
    let far = weights.map(|w| (256 - w) * e.above(last));
    let rows = out.as_chunks_mut::<N>().0.iter_mut();
    for ((line, wy), left) in rows.zip(weights).zip(left) {
        let low = (256 - wy) * e.left(last);
        let columns = line.iter_mut().zip(above).zip(weights.iter().zip(far));
        for ((p, above), (wx, far)) in columns {
            let (vertical, horizontal) = (wy * above + low, wx * left + far);
            let v = match mode {
                mode::SMOOTH => (vertical + horizontal + 256) >> 9,
                mode::SMOOTH_V => (vertical + 128) >> 8,
                _ => (horizontal + 128) >> 8,
            };
            *p = v as u16;
        }
    }
}

/// The Paeth predictor of the basic process (7.11.2.2).
fn paeth(e: &Edges, w: usize, out: &mut [u16]) {
    let corner = e.above(-1);
    for (i, line) in out.chunks_mut(w).enumerate().take(w) {
        let left = e.left(i as i64);
        for (j, p) in line.iter_mut().enumerate() {
            let top = e.above(j as i64);
            let base = top + left - corner;
            let (p_left, p_top, p_corner) = (
                (base - left).abs(),
                (base - top).abs(),
                (base - corner).abs(),
            );
            let v = if p_left <= p_top && p_left <= p_corner {
                left
            } else if p_top <= p_corner {
                top
            } else {
                corner
            };
            *p = v as u16;
        }
    }
}

#[cfg(test)]
mod tests;
