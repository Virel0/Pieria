//! The predictors as the specification lists them, a sample at a time: what the tests compare
//! those of `plain.rs` and `directional.rs` with.

use pieria_av1_tables::DR_INTRA_DERIVATIVE;

use super::plain::weights;
use super::{Call, Edges};
use crate::consts::mode;
use crate::util::{at, clip1, round2};

/// The basic intra prediction process, for `PAETH_PRED`.
pub(super) fn paeth(e: &Edges, pred: &mut [u16], w: usize, h: usize) {
    let corner = e.above(-1);
    for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let left = e.left(i as i32);
        for (j, p) in row.iter_mut().enumerate() {
            let above = e.above(j as i32);
            let base = above + left - corner;
            let (p_left, p_top, p_corner) = (
                (base - left).abs(),
                (base - above).abs(),
                (base - corner).abs(),
            );
            *p = if p_left <= p_top && p_left <= p_corner {
                left
            } else if p_top <= p_corner {
                above
            } else {
                corner
            } as u16;
        }
    }
}

/// The DC intra prediction process.
pub(super) fn dc(e: &Edges, pred: &mut [u16], call: &Call, depth: u32) {
    let (w, h) = (1i32 << call.log2_w, 1i32 << call.log2_h);
    let left: i32 = (0..h).map(|k| e.left(k)).sum();
    let above: i32 = (0..w).map(|k| e.above(k)).sum();
    let value = match (call.have_left, call.have_above) {
        (true, true) => ((left + above + ((w + h) >> 1)) / (w + h)) as u16,
        (true, false) => clip1((left + (h >> 1)) >> call.log2_h, depth),
        (false, true) => clip1((above + (w >> 1)) >> call.log2_w, depth),
        (false, false) => 1 << (depth - 1),
    };
    pred.get_mut(..(w * h) as usize)
        .unwrap_or_default()
        .fill(value);
}

/// The smooth intra prediction process.
pub(super) fn smooth(e: &Edges, pred: &mut [u16], call: &Call) {
    let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
    let (weights_x, weights_y) = (weights(call.log2_w), weights(call.log2_h));
    let (bottom, right) = (e.left(h as i32 - 1), e.above(w as i32 - 1));
    for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
        let (wy, left) = (i32::from(at(weights_y, i)), e.left(i as i32));
        for (j, p) in row.iter_mut().enumerate() {
            let (wx, above) = (i32::from(at(weights_x, j)), e.above(j as i32));
            let vertical = wy * above + (256 - wy) * bottom;
            let horizontal = wx * left + (256 - wx) * right;
            *p = match call.mode {
                mode::SMOOTH => round2(vertical + horizontal, 9),
                mode::SMOOTH_V => round2(vertical, 8),
                _ => round2(horizontal, 8),
            } as u16;
        }
    }
}

/// The directional intra prediction process, from edges that are filtered and upsampled as
/// `up` says (`upsampleAbove`, `upsampleLeft`).
pub(super) fn directional(
    e: &Edges,
    pred: &mut [u16],
    [w, h]: [usize; 2],
    angle: i32,
    [up_above, up_left]: [u32; 2],
) {
    let derivative = |a: i32| i32::from(at(&DR_INTRA_DERIVATIVE, a.max(0) as usize));
    let blend = |a: i32, b: i32, shift: i32| round2(a * (32 - shift) + b * shift, 5) as u16;
    if angle < 90 {
        let dx = derivative(angle);
        let max_base = ((w + h - 1) << up_above) as i32;
        for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
            let at_row = (i as i32 + 1) * dx;
            let shift = ((at_row << up_above) >> 1) & 0x1F;
            for (j, p) in row.iter_mut().enumerate() {
                let base = (at_row >> (6 - up_above)) + ((j as i32) << up_above);
                *p = if base < max_base {
                    blend(e.above(base), e.above(base + 1), shift)
                } else {
                    e.above(max_base) as u16
                };
            }
        }
    } else if angle > 90 && angle < 180 {
        let (dx, dy) = (derivative(180 - angle), derivative(angle - 90));
        for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
            for (j, p) in row.iter_mut().enumerate() {
                let (i, j) = (i as i32, j as i32);
                let at_above = (j << 6) - (i + 1) * dx;
                let base = at_above >> (6 - up_above);
                *p = if base >= -(1 << up_above) {
                    let shift = ((at_above << up_above) >> 1) & 0x1F;
                    blend(e.above(base), e.above(base + 1), shift)
                } else {
                    let at_left = (i << 6) - (j + 1) * dy;
                    let base = at_left >> (6 - up_left);
                    let shift = ((at_left << up_left) >> 1) & 0x1F;
                    blend(e.left(base), e.left(base + 1), shift)
                };
            }
        }
    } else if angle > 180 {
        let dy = derivative(270 - angle);
        for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
            for (j, p) in row.iter_mut().enumerate() {
                let at_col = (j as i32 + 1) * dy;
                let base = (at_col >> (6 - up_left)) + ((i as i32) << up_left);
                let shift = ((at_col << up_left) >> 1) & 0x1F;
                *p = blend(e.left(base), e.left(base + 1), shift);
            }
        }
    } else if angle == 90 {
        for (i, p) in pred.iter_mut().take(w * h).enumerate() {
            *p = e.above((i % w) as i32) as u16;
        }
    } else {
        for (i, row) in pred.chunks_exact_mut(w).take(h).enumerate() {
            row.fill(e.left(i as i32) as u16);
        }
    }
}
