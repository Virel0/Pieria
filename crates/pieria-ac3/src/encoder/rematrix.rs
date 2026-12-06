//! Rematrixing (ETSI TS 102 366, 7.2.6), in 2/0 mode: in each of the four rematrixing bands of
//! each block, `(L + R)/2` and `(L − R)/2` are coded in place of left and right where that
//! takes fewer bits, and the decoder turns them back by adding and subtracting them (6.5).
//!
//! 7.2.6 compares the powers of left, right, their sum and their difference. Coding a pair takes
//! bits in proportion to the logarithm of the product of its powers over the noise allowed, and
//! sum and difference, halved, must each carry half the noise for left and right to carry it
//! all; so they win when the product of the sum's and difference's powers is below four times
//! that of left's and right's, which is when the channels are correlated. Comparing the largest
//! power alone, as 7.2.6's wording reads, would rematrix any two unrelated channels, whose sum is
//! always the strongest, and spread each one's spectrum over both.

use super::frame::Analysis;
use crate::decoder::REMATRIX_EDGES;

/// Decides each block's flags and rematrixes the bands they set, up to bin `end`.
pub(crate) fn apply(a: &mut Analysis, end: usize) {
    let [left, right, ..] = &mut a.coefficients;
    for ((l, r), flags) in left.iter_mut().zip(right.iter_mut()).zip(&mut a.rematrix) {
        for (band, flag) in flags.iter_mut().enumerate() {
            let lo = REMATRIX_EDGES.get(band).copied().unwrap_or(0);
            let hi = REMATRIX_EDGES.get(band + 1).copied().unwrap_or(0).min(end);
            let (Some(l), Some(r)) = (l.get_mut(lo..hi.max(lo)), r.get_mut(lo..hi.max(lo))) else {
                *flag = false;
                continue;
            };
            let mut power = [0f32; 4];
            for (&x, &y) in l.iter().zip(r.iter()) {
                power[0] += x * x;
                power[1] += y * y;
                power[2] += (x + y) * (x + y);
                power[3] += (x - y) * (x - y);
            }
            // Sum and difference, halved, each need half the noise for the same noise in left
            // and right, so they save bits when the product of their powers is below a quarter
            // of left's and right's: when the channels are correlated.
            *flag = power[2] * power[3] < 4.0 * power[0] * power[1];
            if *flag {
                for (x, y) in l.iter_mut().zip(r.iter_mut()) {
                    (*x, *y) = ((*x + *y) * 0.5, (*x - *y) * 0.5);
                }
            }
        }
    }
}
