//! What a block's prediction leaves of it, told before any transform: whether a plane's
//! differences can hold a level worth its bits, from their sums over squares of 8 × 8.
//! Such a sum is what the lowest frequencies are made of, and the noise that makes up most
//! of the differences of film nearly vanishes from it; the plain squared error tells the
//! two apart far worse (`docs/decisions/av1-encoder.md`). Fine detail vanishes from the sums
//! too, so past a small squared error a plane is tried whatever they are.

use super::sample::{Rows, Sample};
use crate::quant::Quantizer;

/// The most energy luma may have left, in squares of the quantizer's step in samples, for
/// a block to go without residual, its transforms not tried, if chroma may too.
const WHOLE: f64 = 4.5;
/// The same for luma's own transform to be left out where chroma's is tried.
const LUMA: f64 = 3.0;
/// The same for each chroma plane's, in squares of chroma's step.
const CHROMA: f64 = 2.0;
/// The most squared error a sample any plane may have left to go without its transform
/// tried, in squares of its step: of the blocks of film within the bounds above, one in
/// thirty has more, and most of those keep levels when tried.
const DETAIL: f64 = 0.03;

/// What a prediction leaves of a plane of a block.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Left {
    /// The squared error, over the samples in the frame.
    pub(crate) error: f64,
    /// [`energy`]'s.
    energy: Option<u64>,
    /// How many samples the plane's block has.
    area: usize,
}

impl Left {
    /// What `pred`, `side` wide, leaves of `source`, its squared error being `error`.
    pub(crate) fn of<T: Sample>(
        (pred, side): (&[T], usize),
        source: Rows<'_, T>,
        error: f64,
    ) -> Self {
        Self {
            error,
            energy: energy(pred, side, source),
            area: side * side,
        }
    }

    /// Whether more is left than `most` squares of `quantizer`'s step in the sums, or than
    /// [`DETAIL`] of one a sample; a plane too small for a sum always has.
    /// Both bounds are `spare` times as wide.
    fn over(&self, quantizer: &Quantizer, most: f64, spare: f64) -> bool {
        let step = f64::from(quantizer.ac()) / 8.0;
        let square = step * step * spare;
        self.energy.is_none_or(|e| e as f64 > most * square)
            || self.error > DETAIL * square * self.area as f64
    }
}

/// The energy of the differences between the samples `source` and their prediction `pred`,
/// `side` wide, in their sums over squares of 8 × 8: a 64th of the sums' squares. None for
/// a block narrower than one square or wider than 32.
fn energy<T: Sample>(pred: &[T], side: usize, source: Rows<'_, T>) -> Option<u64> {
    let mut lines = [0i16; 32];
    let lines = lines.get_mut(..side).filter(|_| side >= 8)?;
    let mut total = 0u64;
    let rows = pred.chunks(8 * side).zip(source.0.chunks(8 * source.1));
    for (pred, from) in rows {
        // Eight differences of 10 bits and a sign fit 16.
        lines.fill(0);
        for (p, s) in pred.chunks(side).zip(from.chunks(source.1)) {
            for ((sum, &p), &s) in lines.iter_mut().zip(p).zip(s) {
                *sum += Into::<u16>::into(s) as i16 - Into::<u16>::into(p) as i16;
            }
        }
        for square in lines.as_chunks::<8>().0 {
            let sum: i32 = square.iter().map(|&v| i32::from(v)).sum();
            total += u64::from(sum.unsigned_abs()).pow(2);
        }
    }
    Some(total / 64)
}

/// Which planes of a block to try a transform of, from what is left of each and the
/// quantizers of luma and chroma, each bound `spare` times what it is for a frame others are
/// predicted from; none if the block goes without residual.
pub(crate) fn tried(
    [y, u, v]: &[Left; 3],
    [luma, chroma]: [&Quantizer; 2],
    spare: f64,
) -> Option<[bool; 3]> {
    let (u, v) = (u.over(chroma, CHROMA, spare), v.over(chroma, CHROMA, spare));
    (u || v || y.over(luma, WHOLE, spare)).then(|| [y.over(luma, LUMA, spare), u, v])
}

#[cfg(test)]
mod tests {
    use super::{Left, energy, tried};
    use crate::quant::Quantizer;

    #[test]
    fn the_energy_is_that_of_the_sums_and_noise_leaves_none() {
        // A flat difference of 3 over 16 × 16: four sums of 192.
        let (pred, source) = (vec![10u8; 256], vec![13u8; 16 * 20]);
        assert_eq!(energy(&pred, 16, (&source, 16)), Some(4 * 192 * 192 / 64));
        // The largest difference of 10 bits, either way, over the largest block.
        for (p, s) in [(0u16, 1023u16), (1023, 0)] {
            let (pred, source) = (vec![p; 1024], vec![s; 1024]);
            let sum = 64 * 1023u64;
            assert_eq!(energy(&pred, 32, (&source, 32)), Some(16 * sum * sum / 64));
        }
        // As much squared error in a checkerboard adds up to nothing.
        let checks: Vec<u8> = (0..256)
            .map(|i| 10 + 6 * ((i + i / 16) % 2) as u8)
            .collect();
        assert_eq!(energy(&vec![13u8; 256], 16, (&checks, 16)), Some(0));
        assert_eq!(energy(&[0u8; 16], 4, (&[9u8; 16], 4)), None);
    }

    #[test]
    fn the_rows_of_a_wider_picture_are_read_by_its_stride() {
        let mut source = vec![200u8; 40 * 8];
        for row in source.chunks_mut(40) {
            row[..8].fill(11);
        }
        assert_eq!(energy(&[10u8; 64], 8, (&source, 40)), Some(64));
    }

    #[test]
    fn a_plane_is_tried_only_past_its_own_bound() {
        let q = [Quantizer::new(8, 120), Quantizer::new(8, 90)];
        let square = |i: usize| (f64::from(q[i].ac()) / 8.0).powi(2);
        let of = |i: usize, steps: f64| Left {
            energy: Some((steps * square(i)) as u64),
            area: 256,
            error: 0.0,
        };
        let ask =
            |y: f64, u: f64, v: f64| tried(&[of(0, y), of(1, u), of(1, v)], [&q[0], &q[1]], 1.0);
        assert_eq!(ask(4.4, 1.9, 1.9), None);
        assert_eq!(ask(4.7, 1.9, 1.9), Some([true, false, false]));
        assert_eq!(ask(2.9, 2.2, 1.9), Some([false, true, false]));
        assert_eq!(ask(3.2, 1.9, 2.2), Some([true, false, true]));
        // Planes too small to say, and one whose detail the sums don't show.
        let small = Left::default();
        let quantizers = [&q[0], &q[1]];
        assert_eq!(
            tried(&[of(0, 1.0), small, small], quantizers, 1.0),
            Some([false, true, true])
        );
        let detail = |share: f64| Left {
            error: share * 256.0 * square(0),
            ..of(0, 1.0)
        };
        let ask = |share: f64| tried(&[detail(share), of(1, 1.0), of(1, 1.0)], quantizers, 1.0);
        assert_eq!(ask(0.029), None);
        assert_eq!(ask(0.031), Some([true, false, false]));
    }
}
