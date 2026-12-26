//! Quantisers within a picture: finer ones where it is smooth, coarser ones where detail hides
//! what they lose.
//!
//! What the eye and SSIM make of an error depends on the variance of the block it is in: SSIM
//! (Wang, Bovik, Sheikh and Simoncelli, "Image quality assessment: from error visibility to
//! structural similarity", IEEE Transactions on Image Processing, 2004) divides by it. So
//! bits do most where every block's error is in proportion to its variance, which makes a
//! macroblock's quantiser follow the logarithm of it: Yeo, Tan and Tan, "On rate distortion
//! optimization using SSIM" (IEEE Transactions on Circuits and Systems for Video Technology,
//! 2013).

use crate::look::rate;
use crate::pixels::sums;
use crate::source::Planes;
use crate::tables::MAX_QP;

/// The most steps a macroblock's quantiser is from its picture's.
pub(crate) const MOST: i32 = 3;

/// The steps for each doubling of the variance, in 64ths.
const STEPS: i32 = 58;

/// The binary logarithm of the squares' sum over an 8x8 block, its mean taken off, that stands
/// for none: about SSIM's constant, twice the variance 29.
const FLAT: u32 = 11;

/// One macroblock in so many tells what is usual in a picture.
const EVERY: usize = 8;

/// How much detail a macroblock has: the mean of its four 8x8 blocks' logarithms of their
/// variances, in 64ths.
#[inline]
pub(crate) fn detail(y: &[[u8; 16]; 16]) -> i32 {
    let logs = sums(y).map(|[sum, squares]| rate(squares - sum * sum / 64, FLAT));
    (logs.iter().sum::<u32>() / 4) as i32
}

/// The mean [`detail`] of a picture's macroblocks, by some of them spread over all rows and
/// columns.
pub(crate) fn usual(source: &Planes<'_>, (columns, rows): (usize, usize)) -> i32 {
    let (mut sum, mut count) = (0i64, 0);
    for row in 0..rows {
        for column in (3 * row % EVERY..columns).step_by(EVERY) {
            sum += i64::from(detail(&source.luma(column, row)));
            count += 1;
        }
    }
    (sum / count.max(1)) as i32
}

/// The steps for a macroblock of [`detail`] `own` in a picture where `usual` is usual, whose
/// others are coded at `steps`, and which is to be `finer` by as many 4096ths of one for what is
/// predicted from it. Past the coarsest quantiser every one is as thrifty, and past the
/// picture's own, `qp`, where it is held back to fewer bits, none is finer.
pub(crate) fn steps(steps: u8, qp: u8, own: i32, usual: i32, finer: i32) -> u8 {
    if steps >= MAX_QP {
        return steps;
    }
    // To the nearest, the products being in 4096ths.
    let off = ((own - usual) * STEPS - finer + 2048) >> 12;
    let least = if steps > qp { 0 } else { -MOST };
    let steps = i32::from(steps) + off.clamp(least, MOST);
    steps.clamp(0, i32::from(MAX_QP)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    #[test]
    fn smooth_macroblocks_are_coded_finer_and_busy_ones_coarser() {
        // Stripes of `tall` either side of grey, of a variance of its square.
        let of = |tall: u8| detail(&[[128 - tall, 128 + tall].repeat(8).try_into().unwrap(); 16]);
        let all = [0, 1, 4, 8, 16, 100].map(of);
        assert!(all.is_sorted() && all[0] == 0, "{all:?}");
        // The logarithms of 1 + 2, 1 + 8 and 1 + 32 are 1.6 and 1.9 apart, at nine tenths of a step
        // each.
        let own = [of(8), of(16), of(32), of(1), of(100)].map(|own| steps(30, 30, own, of(16), 0));
        assert_eq!(own, [29, 30, 32, 27, 33]);
        // The range ends at both sides, and past the coarsest there is nothing to share out.
        let at = |s, qp, tall| steps(s, qp, of(tall), of(16), 0);
        assert_eq!([1, 50].map(|qp| at(qp, qp, 1)), [0, 47]);
        assert_eq!([1, 50, 51, 60].map(|s| at(s, s, 100)), [4, 51, 51, 60]);
        // A picture that is held back has no finer ones.
        assert_eq!([at(30, 29, 1), at(30, 29, 100)], [30, 33]);
    }

    #[test]
    fn detail_and_worth_make_one_sum_that_is_held_to_the_range_once() {
        let whole = |finer: i32| 4096 * finer;
        let of = |own, usual, finer| steps(30, 30, own, usual, whole(finer));
        assert_eq!(
            [2, 0, -2, 5, -5].map(|finer| of(64, 64, finer)),
            [28, 30, 32, 27, 33]
        );
        // Seven steps finer for its detail and five coarser for its worth are two finer.
        let detail = 7 * 4096 / STEPS;
        assert_eq!(of(0, detail, -5), 28);
        // Held back, it is no finer for its worth either.
        assert_eq!(
            [2, -2].map(|finer| steps(30, 29, 64, 64, whole(finer))),
            [30, 32]
        );
    }

    #[test]
    fn what_is_usual_is_taken_from_all_over() {
        // The left half is flat.
        let (columns, rows) = (16, 8);
        let line = (0..16 * columns).map(|x| {
            if x < 8 * columns {
                128
            } else {
                28 + 200 * (x % 2)
            }
        });
        let y: Vec<u8> = line.map(|s| s as u8).collect::<Vec<_>>().repeat(16 * rows);
        let source = Source::of(&y, &[], 16 * columns);
        let source = source.planes();
        let busy = detail(&source.luma(columns - 1, 0));
        assert_eq!(detail(&source.luma(0, 0)), 0);
        assert_eq!(usual(&source, (columns, rows)), busy / 2);
    }
}
