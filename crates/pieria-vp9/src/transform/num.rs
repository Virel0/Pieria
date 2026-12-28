//! The kinds of number the inverse transforms work in ([`Num`]): 32 bits where every
//! product of a conformant stream fits, at 8 bits a sample, and 64 bits above.

/// A number the transforms work in.
pub(crate) trait Num: Copy + Default {
    /// The number of `value`.
    fn of(value: i32) -> Self;
    /// Its value, cut to 32 bits.
    fn get(self) -> i32;
    fn add(self, other: Self) -> Self;
    fn sub(self, other: Self) -> Self;
    /// The product with a cosine, 15 bits and a sign.
    fn mul(self, by: i32) -> Self;
    /// `Round2( self, n )`.
    fn round(self, n: u32) -> Self;
    /// The arithmetic shift right.
    fn shr(self, n: u32) -> Self;
}

impl Num for i32 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        value
    }

    #[inline(always)]
    fn get(self) -> i32 {
        self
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
    fn mul(self, by: i32) -> Self {
        self.wrapping_mul(by)
    }

    #[inline(always)]
    fn round(self, n: u32) -> Self {
        self.wrapping_add(1 << (n - 1)) >> n
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        self >> n
    }
}

impl Num for i64 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        i64::from(value)
    }

    #[inline(always)]
    fn get(self) -> i32 {
        self as i32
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
    fn mul(self, by: i32) -> Self {
        self.wrapping_mul(i64::from(by))
    }

    #[inline(always)]
    fn round(self, n: u32) -> Self {
        self.wrapping_add(1 << (n - 1)) >> n
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        self >> n
    }
}
