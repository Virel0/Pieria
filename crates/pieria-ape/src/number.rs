// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! The numbers the filters and the predictor work in. An encoder's sums may overflow, and a
//! decoder's must then overflow the same way, so the width of every sum is part of the format:
//! 32 bits for samples of up to 24, 64 for samples of 32, and a mix for the 24-bit files of some
//! versions.

/// A number of 32 or 64 bits, whose sums wrap.
pub(crate) trait Number: Copy + Default + PartialOrd {
    fn from_i64(value: i64) -> Self;
    fn to_i64(self) -> i64;
    fn plus(self, other: Self) -> Self;
    fn minus(self, other: Self) -> Self;
    fn times(self, by: i32) -> Self;
    /// Divided by `1 << bits`, rounded down.
    fn down(self, bits: u32) -> Self;
    /// Divided by `by`, rounded to zero.
    fn over(self, by: i32) -> Self;
    fn size(self) -> Self;
}

macro_rules! number {
    ($type:ty) => {
        impl Number for $type {
            #[inline(always)]
            fn from_i64(value: i64) -> Self {
                value as Self
            }
            #[inline(always)]
            fn to_i64(self) -> i64 {
                self as i64
            }
            #[inline(always)]
            fn plus(self, other: Self) -> Self {
                self.wrapping_add(other)
            }
            #[inline(always)]
            fn minus(self, other: Self) -> Self {
                self.wrapping_sub(other)
            }
            #[inline(always)]
            fn times(self, by: i32) -> Self {
                self.wrapping_mul(by as Self)
            }
            #[inline(always)]
            fn down(self, bits: u32) -> Self {
                self >> bits
            }
            #[inline(always)]
            fn over(self, by: i32) -> Self {
                self.wrapping_div(by as Self)
            }
            #[inline(always)]
            fn size(self) -> Self {
                self.wrapping_abs()
            }
        }
    };
}

number!(i32);
number!(i64);

/// Which way a weight moves for a number it was used with: 1 where its 32nd bit is set, as in
/// numbers below zero, −1 where it isn't, and 0 for zero.
#[inline(always)]
pub(crate) fn pull<N: Number>(value: N) -> i32 {
    let value = value.to_i64();
    if value == 0 {
        0
    } else {
        (value >> 30 & 2) as i32 - 1
    }
}

/// −1, 0 or 1: against the sign of `value`.
#[inline(always)]
pub(crate) fn against<N: Number>(value: N) -> i32 {
    let zero = N::default();
    i32::from(value < zero) - i32::from(value > zero)
}

/// The widths a file's sums have.
pub(crate) trait Widths {
    /// Samples and what is predicted of them.
    type Sum: Number;
    /// A filter's weights.
    type Weight: Copy + Default + std::fmt::Debug;

    /// The sum of `inputs` times `weights`, with each weight then moved by its entry of `moves`
    /// times `direction`, which is −1, 0 or 1. All three have the same length, a multiple of 16.
    fn filter(
        weights: &mut [Self::Weight],
        inputs: &[i16],
        moves: &[i16],
        direction: i32,
    ) -> Self::Sum;

    /// `sum` divided by `1 << shift`, rounded to the nearest.
    fn rounded(sum: Self::Sum, shift: u32) -> Self::Sum {
        sum.plus(Self::Sum::from_i64(1 << (shift - 1))).down(shift)
    }

    /// What `a`'s and half of `b`'s sums of products predict.
    fn predicted(a: &[(Self::Sum, i32); 4], b: &[(Self::Sum, i32); 5]) -> Self::Sum {
        products(a).plus(products(b).down(1)).down(10)
    }
}

#[inline(always)]
fn products<N: Number>(terms: &[(N, i32)]) -> N {
    terms.iter().fold(N::default(), |sum, &(value, weight)| {
        sum.plus(value.times(weight))
    })
}

/// For samples of up to 24 bits.
#[derive(Debug)]
pub(crate) struct Narrow;

impl Widths for Narrow {
    type Sum = i32;
    type Weight = i16;

    #[inline(always)]
    fn filter(weights: &mut [i16], inputs: &[i16], moves: &[i16], direction: i32) -> i32 {
        crate::filter::narrow(weights, inputs, moves, direction)
    }
}

/// For the 24-bit files that versions 5.01 to 8.51 wrote, which kept 64 bits of some sums.
#[derive(Debug)]
pub(crate) struct Mixed;

impl Widths for Mixed {
    type Sum = i32;
    type Weight = i16;

    #[inline(always)]
    fn filter(weights: &mut [i16], inputs: &[i16], moves: &[i16], direction: i32) -> i32 {
        crate::filter::narrow(weights, inputs, moves, direction)
    }

    #[inline(always)]
    fn rounded(sum: i32, shift: u32) -> i32 {
        ((i64::from(sum) + (1 << (shift - 1))) >> shift) as i32
    }

    #[inline(always)]
    fn predicted(a: &[(i32, i32); 4], b: &[(i32, i32); 5]) -> i32 {
        let wide = |terms: &[(i32, i32)]| {
            let products = terms.iter().map(|&(v, w)| i64::from(v) * i64::from(w));
            products.sum::<i64>()
        };
        ((wide(a) + (wide(b) >> 1)) >> 10) as i32
    }
}

/// For samples of 32 bits.
#[derive(Debug)]
pub(crate) struct Wide;

impl Widths for Wide {
    type Sum = i64;
    type Weight = i32;

    #[inline(always)]
    fn filter(weights: &mut [i32], inputs: &[i16], moves: &[i16], direction: i32) -> i64 {
        let mut sum = 0;
        for ((weight, &input), &by) in weights.iter_mut().zip(inputs).zip(moves) {
            // Each product keeps 32 bits, their sum 64.
            sum += i64::from(weight.wrapping_mul(i32::from(input)));
            *weight = weight.wrapping_add(i32::from(by) * direction);
        }
        sum
    }
}
