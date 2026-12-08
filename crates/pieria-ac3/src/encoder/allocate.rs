//! The core bit allocation (ETSI TS 102 366, 7.2.12): the parametric model of 6.2 with fixed
//! parameters, and an SNR offset searched for so that the mantissas take as many of the frame's
//! bits as are left after the side information, without going over.
//!
//! The coarse and fine offsets together make one number from 0 to 1023 (`16·csnroffst +
//! fsnroffst`), which lowers the masking curve in steps of 3/16 dB; more of it never takes
//! fewer bits, so a binary search finds the largest that fits.

use super::frame::BLOCKS;
use super::mantissas::{Tally, counted};
use crate::allocation::{self, BINS, Curve, Params};
use crate::tables::BAP;

/// The largest combined SNR offset.
pub(crate) const MAX_OFFSET: u16 = 1023;

/// `sdcycod`, `fdcycod`, `sgaincod`, `dbpbcod` and `floorcod`: E-AC-3's defaults when its
/// frames don't send them (E.1.2.4), used for both kinds.
pub(crate) const CODES: [u8; 5] = [2, 1, 1, 2, 7];

/// `fgaincod` for every channel.
pub(crate) const FGAINCOD: u8 = 4;

/// The SNR offset of the model (6.2.2.7) for combined offset `v`.
pub(crate) fn snr_offset(v: u16) -> i32 {
    (i32::from(v) - 15 * 16) << 2
}

/// What each address in the pointer table adds to a [`Tally`].
const COUNTED: [u64; 64] = counted_by_address();

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; a runs from 0 to 63 over tables of 64"
)]
const fn counted_by_address() -> [u64; 64] {
    let mut table = [0u64; 64];
    let mut a = 0;
    while a < 64 {
        table[a] = counted(BAP[a]);
        a += 1;
    }
    table
}

/// The bit allocation pointers of one channel in one block at offset `v`. At 0, when every
/// offset is zero, no mantissa has bits (6.2.2.1).
pub(crate) fn baps(params: &Params, curve: &Curve, v: u16, out: &mut [u8; BINS]) {
    if v == 0 {
        out.fill(0);
        return;
    }
    allocation::pointers(curve, params.floor, snr_offset(v), &BAP, out);
}

/// The mantissa bits of each block at offset `v`, from each block's channels' curves
/// (`curves[block]`); a block whose curves are the block before's (`same[block]`) takes the
/// same bits.
pub(crate) fn block_bits(
    params: &Params,
    curves: &[Vec<Curve>],
    same: &[bool; BLOCKS],
    v: u16,
) -> [usize; BLOCKS] {
    let mut bits = [0usize; BLOCKS];
    let mut last = 0;
    for ((b, block), &same) in bits.iter_mut().zip(curves).zip(same) {
        if same {
            *b = last;
            continue;
        }
        let mut tally = Tally::default();
        if v > 0 {
            for curve in block {
                allocation::addresses(curve, params.floor, snr_offset(v), |address| {
                    tally.add_counted(COUNTED.get(address).copied().unwrap_or(0));
                });
            }
        }
        *b = tally.bits();
        last = *b;
    }
    bits
}

/// The largest `v` from `low` to `high` for which `fits` holds, given that it holds for
/// every value below one that it holds for; `None` if it doesn't hold for `low`.
pub(crate) fn largest(low: u16, high: u16, mut fits: impl FnMut(u16) -> bool) -> Option<u16> {
    if !fits(low) {
        return None;
    }
    let (mut good, mut bad) = (low, high + 1);
    while bad - good > 1 {
        let mid = good + (bad - good) / 2;
        if fits(mid) {
            good = mid;
        } else {
            bad = mid;
        }
    }
    Some(good)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_largest_that_fits() {
        assert_eq!(largest(0, MAX_OFFSET, |v| v <= 700), Some(700));
        assert_eq!(largest(0, MAX_OFFSET, |_| true), Some(MAX_OFFSET));
        assert_eq!(largest(0, MAX_OFFSET, |_| false), None);
        assert_eq!(largest(5, 9, |v| v <= 5), Some(5));
    }
}
