// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! The adaptive filters of the levels above fast. A filter predicts a number from the last 16 to
//! 1280 it gave, each times a weight, and moves every weight a little after each number, the way
//! that would have made its prediction closer.

use crate::number::{Number, Widths, against, pull};

/// How many numbers a filter takes before its history moves back to the start of its buffers.
const WINDOW: usize = 512;

/// One filter and its history.
#[derive(Debug)]
pub(crate) struct Filter<W: Widths> {
    /// How far the sum of products is above the prediction, in bits.
    shift: u32,
    /// Whether weights move as before version 3.98.
    old: bool,
    weights: Vec<W::Weight>,
    /// The last numbers given, cut to 16 bits: as many as there are weights from `at` on.
    inputs: Vec<i16>,
    /// What each of `inputs` moves its weight by.
    moves: Vec<i16>,
    at: usize,
    /// How far from zero the last numbers were.
    average: W::Sum,
}

impl<W: Widths> Filter<W> {
    /// A filter of `order` weights, a multiple of 16.
    pub(crate) fn new(order: usize, shift: u32, old: bool) -> Self {
        Self {
            shift,
            old,
            weights: vec![W::Weight::default(); order],
            inputs: vec![0; order + WINDOW],
            moves: vec![0; order + WINDOW],
            at: 0,
            average: W::Sum::default(),
        }
    }

    /// Forgets everything, as at the start of a frame.
    pub(crate) fn reset(&mut self) {
        self.weights.fill(W::Weight::default());
        self.inputs.fill(0);
        self.moves.fill(0);
        self.at = 0;
        self.average = W::Sum::default();
    }

    /// The number whose difference from the prediction is `difference`.
    #[inline(always)]
    pub(crate) fn next(&mut self, difference: W::Sum) -> W::Sum {
        let end = self.at + self.weights.len();
        let inputs = self.inputs.get(self.at..end).unwrap_or_default();
        let moves = self.moves.get(self.at..end).unwrap_or_default();
        let sum = W::filter(&mut self.weights, inputs, moves, against(difference));
        let number = difference.plus(W::rounded(sum, self.shift));
        if let Some(input) = self.inputs.get_mut(end) {
            let number = number.to_i64();
            *input = number.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
        }
        if let Some(moves) = self.moves.get_mut(end - 8..=end) {
            Self::move_by(moves, number, &mut self.average, self.old);
        }
        self.at += 1;
        if self.at == WINDOW {
            self.inputs.copy_within(WINDOW.., 0);
            self.moves.copy_within(WINDOW.., 0);
            self.at = 0;
        }
        number
    }

    /// Sets the last of `moves`, that of `number`, and halves some before it: by how far
    /// `number` is from zero next to the numbers before it, or in old files by its sign alone.
    #[inline(always)]
    fn move_by(moves: &mut [i16], number: W::Sum, average: &mut W::Sum, old: bool) {
        let Some(moves) = moves.first_chunk_mut::<9>() else {
            return;
        };
        let [eighth, _, _, _, fourth, _, second, first, last] = moves;
        let way = pull(number) as i16;
        *eighth >>= 1;
        if old {
            *last = way * 4;
            *fourth >>= 1;
            return;
        }
        let size = number.size();
        *last = way
            * if size > average.times(3) {
                32
            } else if size > average.times(4).over(3) {
                16
            } else {
                8
            };
        *average = average.plus(size.minus(*average).over(16));
        *first >>= 1;
        *second >>= 1;
    }
}

/// [`Widths::filter`] with 16-bit weights, whose sum keeps 32 bits.
#[inline(always)]
pub(crate) fn narrow(weights: &mut [i16], inputs: &[i16], moves: &[i16], direction: i32) -> i32 {
    let direction = direction as i16;
    let (weights, _) = weights.as_chunks_mut::<16>();
    let (inputs, _) = inputs.as_chunks::<16>();
    let (moves, _) = moves.as_chunks::<16>();
    let mut sums = [0i32; 16];
    for ((weights, inputs), &moves) in weights.iter_mut().zip(inputs).zip(moves) {
        // Copies of all sixteen, so the compiler sees that nothing it writes is read again.
        let mut moved = *weights;
        for ((sum, weight), &input) in sums.iter_mut().zip(moved).zip(inputs) {
            *sum = sum.wrapping_add(i32::from(weight) * i32::from(input));
        }
        for (weight, by) in moved.iter_mut().zip(moves) {
            *weight = weight.wrapping_add(by.wrapping_mul(direction));
        }
        *weights = moved;
    }
    sums.iter().fold(0, |sum, &part| sum.wrapping_add(part))
}

#[cfg(test)]
mod tests;
