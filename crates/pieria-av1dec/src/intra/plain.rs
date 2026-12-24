//! The intra predictors that only weigh the edges: Paeth (7.11.2.2), the recursive filter
//! (7.11.2.3), DC (7.11.2.5) and the smooth ones (7.11.2.6).

use pieria_av1_tables::{
    INTRA_FILTER_TAPS, SM_WEIGHTS_TX_4X4, SM_WEIGHTS_TX_8X8, SM_WEIGHTS_TX_16X16,
    SM_WEIGHTS_TX_32X32, SM_WEIGHTS_TX_64X64,
};

use super::{Call, Edges};
use crate::consts::mode;
use crate::util::{at, clip1, put, round2, round2_signed};

/// `INTRA_FILTER_SCALE_BITS`.
const FILTER_SCALE_BITS: u32 = 4;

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

/// The recursive intra prediction process, for filter intra.
pub(super) fn recursive(e: &Edges, pred: &mut [u16], w: usize, h: usize, mode: usize, depth: u32) {
    let value = |pred: &[u16], i: i32, j: i32| {
        if i < 0 {
            e.above(j)
        } else if j < 0 {
            e.left(i)
        } else {
            i32::from(at(pred, i as usize * w + j as usize))
        }
    };
    for i2 in 0..(h >> 1) as i32 {
        for j4 in 0..(w >> 2) as i32 {
            let mut p = [0i32; 7];
            for (i, slot) in p.iter_mut().enumerate() {
                let i = i as i32;
                *slot = if i < 5 {
                    value(pred, (i2 << 1) - 1, (j4 << 2) + i - 1)
                } else {
                    value(pred, (i2 << 1) + i - 5, (j4 << 2) - 1)
                };
            }
            for at8 in 0..8usize {
                let taps = INTRA_FILTER_TAPS
                    .get((mode * 8 + at8) * 7..(mode * 8 + at8 + 1) * 7)
                    .unwrap_or_default();
                let pr: i32 = taps.iter().zip(&p).map(|(&t, &s)| i32::from(t) * s).sum();
                let out = clip1(
                    round2_signed(i64::from(pr), FILTER_SCALE_BITS) as i32,
                    depth,
                );
                let (i1, j1) = (at8 >> 2, at8 & 3);
                put(
                    pred,
                    ((i2 as usize) * 2 + i1) * w + (j4 as usize) * 4 + j1,
                    out,
                );
            }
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

/// `Sm_Weights_Tx_*` for a side of `1 << log2` samples.
fn weights(log2: usize) -> &'static [u8] {
    match log2 {
        2 => &SM_WEIGHTS_TX_4X4,
        3 => &SM_WEIGHTS_TX_8X8,
        4 => &SM_WEIGHTS_TX_16X16,
        5 => &SM_WEIGHTS_TX_32X32,
        _ => &SM_WEIGHTS_TX_64X64,
    }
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
