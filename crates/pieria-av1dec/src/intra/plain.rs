//! The intra predictors that only weigh the edges: Paeth (7.11.2.2), the recursive filter
//! (7.11.2.3), DC (7.11.2.5) and the smooth ones (7.11.2.6).

use pieria_av1_tables::{
    INTRA_FILTER_TAPS, SM_WEIGHTS_TX_4X4, SM_WEIGHTS_TX_8X8, SM_WEIGHTS_TX_16X16,
    SM_WEIGHTS_TX_32X32, SM_WEIGHTS_TX_64X64,
};

use super::{Call, Edges};
use crate::consts::mode;
use crate::util::{at, clip1, put, round2_signed};

/// `INTRA_FILTER_SCALE_BITS`.
const FILTER_SCALE_BITS: u32 = 4;

/// The basic intra prediction process, for `PAETH_PRED`.
pub(super) fn paeth(e: &Edges, pred: &mut [u16], w: usize, h: usize) {
    let corner = e.above(-1);
    let above = e.above_from(0).get(..w).unwrap_or_default();
    for (row, &left) in pred.chunks_exact_mut(w).zip(e.left_from(0)).take(h) {
        let left = i32::from(left);
        for (p, &above) in row.iter_mut().zip(above) {
            let above = i32::from(above);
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
    let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
    let sum = |edge: &[u16], n: usize| -> i32 { edge.iter().take(n).map(|&s| i32::from(s)).sum() };
    let (left, above) = (sum(e.left_from(0), h), sum(e.above_from(0), w));
    let (w, h) = (w as i32, h as i32);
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
pub(super) fn weights(log2: usize) -> &'static [u8] {
    match log2 {
        2 => &SM_WEIGHTS_TX_4X4,
        3 => &SM_WEIGHTS_TX_8X8,
        4 => &SM_WEIGHTS_TX_16X16,
        5 => &SM_WEIGHTS_TX_32X32,
        _ => &SM_WEIGHTS_TX_64X64,
    }
}

/// [`smooth`] for samples of 8 bits.
pub(super) fn smooth_bytes(e: &Edges, pred: &mut [u16], call: &Call) {
    match call.log2_w {
        2 => smooth_rows::<4>(e, pred, call),
        3 => smooth_rows::<8>(e, pred, call),
        4 => smooth_rows::<16>(e, pred, call),
        5 => smooth_rows::<32>(e, pred, call),
        _ => smooth_rows::<64>(e, pred, call),
    }
}

/// [`smooth_bytes`] in rows of `W`: two samples of 8 bits by weights that sum to 256 stay
/// within 16 bits, the rounding included.
fn smooth_rows<const W: usize>(e: &Edges, pred: &mut [u16], call: &Call) {
    let (weights_x, weights_y) = (weights(call.log2_w), weights(call.log2_h));
    let (Some(above), Some(weights_x)) = (
        e.above_from(0).first_chunk::<W>(),
        weights_x.first_chunk::<W>(),
    ) else {
        return;
    };
    let last = |edge: &[u16], log2: usize| edge.get((1 << log2) - 1).copied().unwrap_or_default();
    let bottom = last(e.left_from(0), call.log2_h);
    let right = last(e.above_from(0), call.log2_w);
    let weights_x = weights_x.map(u16::from);
    // What the last sample above adds to each column.
    let far = weights_x.map(|wx| (256 - wx).wrapping_mul(right));
    let edge = weights_y.iter().zip(e.left_from(0));
    for (row, (&wy, &left)) in pred.as_chunks_mut::<W>().0.iter_mut().zip(edge) {
        let wy = u16::from(wy);
        // And what the last on the left adds to this row.
        let down = (256 - wy).wrapping_mul(bottom);
        let by_y = |above: u16| wy.wrapping_mul(above).wrapping_add(down);
        let by_x = |wx: u16, far: u16| wx.wrapping_mul(left).wrapping_add(far);
        let columns = row
            .iter_mut()
            .zip(above.iter().zip(weights_x.iter().zip(&far)));
        match call.mode {
            mode::SMOOTH => columns.for_each(|(p, (&above, (&wx, &far)))| {
                // Half the sum, rounded down, which the last rounding takes no notice of.
                let (a, b) = (by_y(above), by_x(wx, far));
                *p = ((a & b) + ((a ^ b) >> 1)).wrapping_add(128) >> 8;
            }),
            mode::SMOOTH_V => {
                columns.for_each(|(p, (&above, _))| *p = by_y(above).wrapping_add(128) >> 8);
            }
            _ => columns.for_each(|(p, (_, (&wx, &far)))| {
                *p = by_x(wx, far).wrapping_add(128) >> 8;
            }),
        }
    }
}

/// The smooth intra prediction process, a row at a time, for samples of any depth.
pub(super) fn smooth(e: &Edges, pred: &mut [u16], call: &Call) {
    let (w, h) = (1usize << call.log2_w, 1usize << call.log2_h);
    let (weights_x, weights_y) = (weights(call.log2_w), weights(call.log2_h));
    let (bottom, right) = (e.left(h as i32 - 1), e.above(w as i32 - 1));
    let above = e.above_from(0).get(..w).unwrap_or_default();
    let rows = pred
        .chunks_exact_mut(w)
        .zip(weights_y.iter().zip(e.left_from(0)));
    for (row, (&wy, &left)) in rows.take(h) {
        let (wy, left) = (i32::from(wy), i32::from(left));
        // What the bottom sample adds to a column, with the rounding.
        let down = (256 - wy) * bottom;
        let each = row.iter_mut().zip(above.iter().zip(weights_x));
        match call.mode {
            mode::SMOOTH => {
                for (p, (&above, &wx)) in each {
                    let wx = i32::from(wx);
                    let across = wx * left + (256 - wx) * right;
                    *p = ((wy * i32::from(above) + down + across + 256) >> 9) as u16;
                }
            }
            mode::SMOOTH_V => {
                for (p, (&above, _)) in each {
                    *p = ((wy * i32::from(above) + down + 128) >> 8) as u16;
                }
            }
            _ => {
                for (p, (_, &wx)) in each {
                    let wx = i32::from(wx);
                    *p = ((wx * left + (256 - wx) * right + 128) >> 8) as u16;
                }
            }
        }
    }
}
