//! How large the numbers of a transform grow. Every number a pass of [`super::fast`] keeps, and
//! every product it adds, is a sum of what goes in, each times a weight between -1 and 1 (a test
//! works the weights out for every kind and size; products count in units of their 14 bits of
//! fraction). So no number of either pass is above the sum of the block's coefficients, signs
//! dropped, but for the rounding, which the same test bounds at [`ROUNDING`]. That sum says
//! before the transform runs which kind of number holds all of it.

/// Below this sum the numbers stay within 16 bits and their products within 32, as at 8 bits
/// a sample.
pub(crate) const SIXTEEN: u32 = 30_000;

/// Below this sum the products stay within 32 bits.
pub(crate) const THIRTY_TWO: u32 = 130_000;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    /// The most that rounding moves a number of either pass.
    const ROUNDING: f64 = 1000.0;

    use super::{SIXTEEN, THIRTY_TWO};
    use crate::simd::{self, Work};
    use crate::transform::Inverse;
    use crate::transform::fast::{Kind, pass};
    use crate::transform::num::Num;

    thread_local! {
        /// The largest weight seen, and the most rounding may have moved a number.
        static MOST: Cell<[f64; 2]> = const { Cell::new([0.0; 2]) };
    }

    /// How much of each number that goes in a number of the transform holds, and the most
    /// rounding may have moved it.
    #[derive(Clone, Copy)]
    struct Weights([f64; 32], f64);

    impl Weights {
        fn seen(self) -> Self {
            let [most, moved] = MOST.get();
            let most = self.0.iter().fold(most, |m, w| w.abs().max(m));
            MOST.set([most, moved.max(self.1)]);
            self
        }
        fn with(self, other: Self, f: impl Fn(f64, f64) -> f64) -> Self {
            let moved = [(self.1, other.1), (self.1, -other.1)].map(|(a, b)| f(a, b).abs());
            Self(
                std::array::from_fn(|i| f(self.0[i], other.0[i])),
                moved[0].max(moved[1]),
            )
        }
    }

    impl Num for Weights {
        type Has = ();
        type Wide = Self;
        const LANES: usize = 1;
        fn splat((): (), _: i32) -> Self {
            Self([0.0; 32], 0.0)
        }
        fn load((): (), _: &[i32]) -> Self {
            Self([0.0; 32], 0.0)
        }
        fn store(self, _: &mut [i32]) {}
        fn add(self, other: Self) -> Self {
            self.with(other, |a, b| a + b).seen()
        }
        fn sub(self, other: Self) -> Self {
            self.with(other, |a, b| a - b).seen()
        }
        fn shift(self, n: u32) -> Self {
            Self(
                self.0.map(|w| w / f64::from(1 << n)),
                self.1 / f64::from(1 << n) + 0.5,
            )
        }
        fn madd(self, other: Self, c: i32, d: i32) -> Self {
            let (c, d) = (f64::from(c) / 16384.0, f64::from(d) / 16384.0);
            // Each product on its own first.
            self.with(other, |a, _| a * c).seen();
            self.with(other, |_, b| b * d).seen();
            self.with(other, |a, b| a * c + b * d).seen()
        }
        fn wide_add(a: Self, b: Self) -> Self {
            a.with(b, |a, b| a + b).seen()
        }
        fn wide_sub(a: Self, b: Self) -> Self {
            a.with(b, |a, b| a - b).seen()
        }
        fn narrow((): (), wide: Self) -> Self {
            Self(wide.0, wide.1 + 0.5).seen()
        }
    }

    #[test]
    fn no_number_weighs_a_coefficient_more_than_once() {
        for (kind, sizes) in [(Kind::Dct, 2..6), (Kind::Adst, 2..5), (Kind::Wht(0), 2..3)] {
            for n in sizes {
                // The first pass, then the second over 32 numbers the first gave.
                let mut moved = 0.0;
                for _ in 0..2 {
                    MOST.set([0.0; 2]);
                    pass::<Weights>(
                        (),
                        (n, kind, 0),
                        |i| {
                            let one = std::array::from_fn(|k| f64::from(u8::from(k == i)));
                            Weights(one, moved)
                        },
                        |_, v| {
                            v.seen();
                        },
                    );
                    let [most, by] = MOST.get();
                    assert!((0.9..=1.0).contains(&most), "{kind:?} {n}: {most}");
                    moved = by;
                }
                assert!(moved < ROUNDING, "{kind:?} {n}: {moved}");
            }
        }
        // The last pass adds up to 32 more before it shifts.
        assert!(f64::from(SIXTEEN) + ROUNDING + 32.0 < 32768.0);
        assert!((f64::from(THIRTY_TWO) + ROUNDING) * 16384.0 < 2_147_483_648.0);
    }

    #[test]
    fn sums_just_below_a_bound_transform_as_in_64_bits() {
        let mut seed = 0xA5A5_1234_0F0F_9871u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as usize
        };
        for round in 0..if cfg!(miri) { 16 } else { 4000 } {
            let n = 2 + round % 4;
            let n0 = 1usize << n;
            let tx_type = if n == 5 { 0 } else { (round / 4 % 4) as u8 };
            let lossless = n == 2 && round % 5 == 0;
            let bound = [SIXTEEN, THIRTY_TWO][round / 16 % 2] as i32;
            // The whole sum on one coefficient, or shared among a few.
            let some = [1, 2, 7, n0 * n0][next() % 4];
            let mut block = vec![0i32; n0 * n0];
            for _ in 0..some {
                let each = (bound - 1) / some as i32;
                block[next() % (n0 * n0)] += if next() % 2 == 0 { each } else { -each };
            }
            assert!(block.iter().map(|v| v.unsigned_abs()).sum::<u32>() < bound as u32);
            let job = |block| Inverse {
                block,
                n,
                tx_type,
                lossless,
                rows: n0,
            };
            let (mut wide, mut narrow) = (block.clone(), block);
            job(&mut wide).run::<i64>(());
            if bound as u32 == SIXTEEN {
                simd::work(job(&mut narrow));
            } else {
                job(&mut narrow).run::<i32>(());
            }
            assert_eq!(narrow, wide, "round {round}: n {n}, type {tx_type}, {some}");
        }
    }
}
