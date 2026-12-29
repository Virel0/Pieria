//! The kinds of number the inverse transforms work in ([`Num`]): one number of 32 bits,
//! or of 64 for a block whose products may not fit 32 ([`super::reach`]); or eight numbers of
//! 16 bits in the lanes of a register or of an array, each a row or a column of its own.
//!
//! Sixteen bits hold every number the transforms keep at 8 bits a sample (8.7.1.1), and above
//! that for a block whose coefficients add up to little enough ([`super::reach`]); the
//! products of two of them with cosines are taken in 32 bits ([`Num::Wide`]) and rounded
//! back. A stream that breaks the rule gets the low bits, the same in a register as in an
//! array.

/// Numbers the transforms work in: one, or as many as [`Num::LANES`].
pub(crate) trait Num: Copy {
    /// What says the processor has the instructions.
    type Has: Copy;
    /// The sum of two products with cosines, before it is rounded.
    type Wide: Copy;
    /// How many numbers one holds.
    const LANES: usize;
    /// `value` in every lane.
    fn splat(has: Self::Has, value: i32) -> Self;
    /// The first numbers of `from`, one for each lane; 0 where it ends.
    fn load(has: Self::Has, from: &[i32]) -> Self;
    /// Writes the lanes to `to`, as far as it goes.
    fn store(self, to: &mut [i32]);
    fn add(self, other: Self) -> Self;
    fn sub(self, other: Self) -> Self;
    /// The arithmetic shift right.
    fn shift(self, n: u32) -> Self;
    /// `self * c + other * d`, the factors cosines of 15 bits and a sign.
    fn madd(self, other: Self, c: i32, d: i32) -> Self::Wide;
    fn wide_add(a: Self::Wide, b: Self::Wide) -> Self::Wide;
    fn wide_sub(a: Self::Wide, b: Self::Wide) -> Self::Wide;
    /// `Round2( wide, 14 )`.
    fn narrow(has: Self::Has, wide: Self::Wide) -> Self;
    /// `Round2( self, n )`.
    #[inline(always)]
    fn round(self, has: Self::Has, n: u32) -> Self {
        self.add(Self::splat(has, 1 << (n - 1))).shift(n)
    }
}

/// One number of `$kind`.
macro_rules! one {
    ($kind:ty) => {
        impl Num for $kind {
            type Has = ();
            type Wide = $kind;
            const LANES: usize = 1;

            #[inline(always)]
            fn splat((): (), value: i32) -> Self {
                <$kind>::from(value)
            }

            #[inline(always)]
            fn load((): (), from: &[i32]) -> Self {
                <$kind>::from(from.first().copied().unwrap_or(0))
            }

            #[inline(always)]
            fn store(self, to: &mut [i32]) {
                if let Some(slot) = to.first_mut() {
                    *slot = self as i32;
                }
            }

            #[inline(always)]
            fn add(self, other: Self) -> Self {
                self.wrapping_add(other)
            }

            #[inline(always)]
            fn sub(self, other: Self) -> Self {
                self.wrapping_sub(other)
            }

            #[inline(always)]
            fn shift(self, n: u32) -> Self {
                self >> n
            }

            #[inline(always)]
            fn madd(self, other: Self, c: i32, d: i32) -> Self {
                let (c, d) = (<$kind>::from(c), <$kind>::from(d));
                self.wrapping_mul(c).wrapping_add(other.wrapping_mul(d))
            }

            #[inline(always)]
            fn wide_add(a: Self, b: Self) -> Self {
                a.wrapping_add(b)
            }

            #[inline(always)]
            fn wide_sub(a: Self, b: Self) -> Self {
                a.wrapping_sub(b)
            }

            #[inline(always)]
            fn narrow((): (), wide: Self) -> Self {
                wide.wrapping_add(1 << 13) >> 14
            }
        }
    };
}

one!(i32);
one!(i64);

/// The twin of a register of eight numbers of 16 bits.
impl Num for [i16; 8] {
    type Has = ();
    type Wide = [i32; 8];
    const LANES: usize = 8;

    #[inline(always)]
    fn splat((): (), value: i32) -> Self {
        [value as i16; 8]
    }

    #[inline(always)]
    fn load((): (), from: &[i32]) -> Self {
        let mut lanes = [0; 8];
        lanes
            .iter_mut()
            .zip(from)
            .for_each(|(lane, &v)| *lane = v as i16);
        lanes
    }

    #[inline(always)]
    fn store(self, to: &mut [i32]) {
        to.iter_mut()
            .zip(self)
            .for_each(|(slot, v)| *slot = i32::from(v));
    }

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        let mut out = self;
        out.iter_mut()
            .zip(other)
            .for_each(|(a, b)| *a = a.wrapping_add(b));
        out
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        let mut out = self;
        out.iter_mut()
            .zip(other)
            .for_each(|(a, b)| *a = a.wrapping_sub(b));
        out
    }

    #[inline(always)]
    fn shift(self, n: u32) -> Self {
        self.map(|a| a >> n)
    }

    #[inline(always)]
    fn madd(self, other: Self, c: i32, d: i32) -> [i32; 8] {
        let mut out = [0; 8];
        for ((o, a), b) in out.iter_mut().zip(self).zip(other) {
            *o = (i32::from(a) * c).wrapping_add(i32::from(b) * d);
        }
        out
    }

    #[inline(always)]
    fn wide_add(a: [i32; 8], b: [i32; 8]) -> [i32; 8] {
        let mut out = a;
        out.iter_mut()
            .zip(b)
            .for_each(|(a, b)| *a = a.wrapping_add(b));
        out
    }

    #[inline(always)]
    fn wide_sub(a: [i32; 8], b: [i32; 8]) -> [i32; 8] {
        let mut out = a;
        out.iter_mut()
            .zip(b)
            .for_each(|(a, b)| *a = a.wrapping_sub(b));
        out
    }

    #[inline(always)]
    fn narrow((): (), wide: [i32; 8]) -> Self {
        wide.map(|w| (w.wrapping_add(1 << 13) >> 14) as i16)
    }
}
