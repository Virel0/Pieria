//! A sample as a plane holds it: a byte for a picture of 8 bits, 16 bits for one of 10.
//! What differs between the two is here, so that the rest is written once.

use crate::simd;

/// A block of samples where it lies: the samples from its first on, and how far apart its
/// rows start.
pub(crate) type Rows<'a, T> = (&'a [T], usize);

/// A sample of a plane.
pub(crate) trait Sample:
    Copy + Default + Eq + Ord + Send + Sync + std::fmt::Debug + Into<u16> + Into<i32> + 'static
{
    /// The bit depth of the pictures held in such samples.
    const DEPTH: u8;

    /// `v` as a sample, which it must fit.
    fn of(v: u16) -> Self;

    /// The sum of absolute differences of the `n` × `n` blocks `block` and `against`, or
    /// of `block` and the means, rounded up, of each sample of `against` and the one
    /// `mean_with` after it; or the sum of its first rows once that is `stop` or more.
    fn sad(
        block: Rows<'_, Self>,
        against: Rows<'_, Self>,
        mean_with: Option<usize>,
        n: usize,
        stop: u64,
    ) -> u64;

    /// The first pass of 7.11.3.4: `out[r][c] = Round2(Σt source[r][c + t] · taps[t], 3)`
    /// for `rows` rows of `w` outputs.
    fn along(source: Rows<'_, Self>, size: (usize, usize), taps: &[i16; 8], out: &mut [i16]);

    /// The second pass of 7.11.3.4 and the clip of 7.11.3.1:
    /// `out[r][c] = Clip3(0, max, Round2(Σt input[r + t][c] · taps[t], 11))` for `h` rows of
    /// `w` outputs, `input` holding `h + 7` rows of `w`.
    fn down(input: &[i16], size: (usize, usize), taps: &[i16; 8], out: &mut [Self]);
}

/// The largest sample of a depth.
pub(crate) fn most<T: Sample>() -> u16 {
    (1u16 << T::DEPTH) - 1
}

impl Sample for u8 {
    const DEPTH: u8 = 8;

    #[inline(always)]
    fn of(v: u16) -> Self {
        v as u8
    }

    #[inline]
    fn sad(
        block: Rows<'_, Self>,
        against: Rows<'_, Self>,
        mean_with: Option<usize>,
        n: usize,
        stop: u64,
    ) -> u64 {
        let pair = simd::bytes::Pair {
            block,
            against,
            mean_with,
            n,
        };
        simd::bytes::sad(simd::level(), &pair, stop)
    }

    fn along(source: Rows<'_, Self>, size: (usize, usize), taps: &[i16; 8], out: &mut [i16]) {
        simd::taps::bytes::along(simd::level(), source, size, taps, out);
    }

    fn down(input: &[i16], size: (usize, usize), taps: &[i16; 8], out: &mut [Self]) {
        simd::taps::bytes::down(simd::level(), input, size, taps, out);
    }
}

impl Sample for u16 {
    const DEPTH: u8 = 10;

    #[inline(always)]
    fn of(v: u16) -> Self {
        v
    }

    #[inline]
    fn sad(
        block: Rows<'_, Self>,
        against: Rows<'_, Self>,
        mean_with: Option<usize>,
        n: usize,
        stop: u64,
    ) -> u64 {
        let pair = simd::rows::Pair {
            block,
            against,
            mean_with,
            n,
        };
        simd::rows::sad_block(simd::level(), &pair, stop)
    }

    fn along(source: Rows<'_, Self>, size: (usize, usize), taps: &[i16; 8], out: &mut [i16]) {
        simd::taps::along(simd::level(), source, size, taps, false, out);
    }

    fn down(input: &[i16], size: (usize, usize), taps: &[i16; 8], out: &mut [Self]) {
        simd::taps::down(simd::level(), input, size, taps, most::<Self>(), out);
    }
}
