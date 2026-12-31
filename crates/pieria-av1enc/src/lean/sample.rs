//! A sample as a plane holds it: a byte for a picture of 8 bits, 16 bits for one of 10.
//! What differs between the two is here, so that the rest is written once.

use crate::planes_in::{Given, Planes, rows};
use crate::simd;
use crate::simd::cdef::Tap;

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

    /// [`simd::three::three`], for samples it has code for.
    #[inline]
    fn three(_: Rows<'_, Self>, _: [(&[Self], usize, usize); 2], _: usize) -> Option<[u64; 3]> {
        None
    }

    /// The sum of the squared differences of `a` and `b`, as long as the shorter, at most
    /// 64 samples.
    fn squares(a: &[Self], b: &[Self]) -> u32;

    /// The planes `given` holds, of the width and height `sizes` gives, if they are of such
    /// samples.
    fn planes(given: &Given, sizes: [(usize, usize); 3]) -> Option<[Rows<'_, Self>; 3]>;

    /// The samples `wide` holds, each of which fits one of these: where they lie if they
    /// are of this size, else copied into `room`.
    fn held<'a>(wide: &'a [u16], room: &'a mut Vec<Self>) -> &'a [Self];

    /// The CDEF filter (7.15.3) of the block of 8 × 8 samples whose first lies two rows
    /// and two columns into `window`, rows `stride` apart, with `taps`, into `out`; false,
    /// with nothing written, if the window doesn't hold the rows the taps read.
    fn cdef(window: &[Self], stride: usize, taps: &[Tap], out: &mut [[Self; 8]; 8]) -> bool;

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

/// Copies `line`, a row of a block, to the start of `row` if it holds as much: rows as long
/// as blocks are without a call for each.
#[inline(always)]
pub(crate) fn copy_line<T: Copy>(line: &[T], row: &mut [T]) {
    #[inline(always)]
    fn of<const N: usize, T: Copy>(line: &[T], row: &mut [T]) {
        if let (Some(line), Some(row)) = (line.first_chunk::<N>(), row.first_chunk_mut::<N>()) {
            *row = *line;
        }
    }
    match line.len() {
        4 => of::<4, T>(line, row),
        8 => of::<8, T>(line, row),
        16 => of::<16, T>(line, row),
        32 => of::<32, T>(line, row),
        64 => of::<64, T>(line, row),
        n => {
            if let Some(row) = row.get_mut(..n) {
                row.copy_from_slice(line);
            }
        }
    }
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

    #[inline]
    fn three(
        block: Rows<'_, Self>,
        sides: [(&[Self], usize, usize); 2],
        n: usize,
    ) -> Option<[u64; 3]> {
        simd::three::three(simd::level(), block, sides, n)
    }

    fn planes(given: &Given, sizes: [(usize, usize); 3]) -> Option<[Rows<'_, Self>; 3]> {
        match given {
            Given::Own(Planes::Eight(planes)) => {
                Some(rows(planes.each_ref().map(Vec::as_slice), sizes))
            }
            Given::Shared(picture) => Some([0, 1, 2].map(|plane| picture.plane(plane))),
            Given::Own(Planes::Ten(_)) => None,
        }
    }

    fn held<'a>(wide: &'a [u16], room: &'a mut Vec<Self>) -> &'a [Self] {
        room.clear();
        room.extend(wide.iter().map(|&s| s as u8));
        room
    }

    #[inline(always)]
    fn cdef(window: &[Self], stride: usize, taps: &[Tap], out: &mut [[Self; 8]; 8]) -> bool {
        let block = simd::cdef::bytes::Block {
            window,
            stride,
            own: 2 * stride + 2,
        };
        simd::cdef::bytes::filter_block(simd::level(), &block, taps, out)
    }

    #[inline(always)]
    fn squares(a: &[Self], b: &[Self]) -> u32 {
        // A difference fits a byte and its square 16 bits, so the compiler multiplies
        // sixteen at a time and adds them up in pairs.
        let mut sum = 0u32;
        for (&x, &y) in a.iter().zip(b) {
            let d = u16::from(x.abs_diff(y));
            sum += u32::from(d * d);
        }
        sum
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

    fn planes(given: &Given, sizes: [(usize, usize); 3]) -> Option<[Rows<'_, Self>; 3]> {
        match given {
            Given::Own(Planes::Ten(planes)) => {
                Some(rows(planes.each_ref().map(Vec::as_slice), sizes))
            }
            _ => None,
        }
    }

    fn held<'a>(wide: &'a [u16], _: &'a mut Vec<Self>) -> &'a [Self] {
        wide
    }

    #[inline(always)]
    fn cdef(window: &[Self], stride: usize, taps: &[Tap], out: &mut [[Self; 8]; 8]) -> bool {
        let block = simd::cdef::Block {
            window,
            stride,
            own: 2 * stride + 2,
            n: 8,
        };
        simd::cdef::filter_block(simd::level(), &block, taps, out)
    }

    #[inline(always)]
    fn squares(a: &[Self], b: &[Self]) -> u32 {
        // Differences of 10 bits and a sign in 16-bit lanes, their squares added in 32.
        let mut sum = 0i32;
        for (&x, &y) in a.iter().zip(b) {
            let d = i32::from((x as i16).wrapping_sub(y as i16));
            sum = sum.wrapping_add(d * d);
        }
        sum as u32
    }

    fn along(source: Rows<'_, Self>, size: (usize, usize), taps: &[i16; 8], out: &mut [i16]) {
        simd::taps::along(simd::level(), source, size, taps, false, out);
    }

    fn down(input: &[i16], size: (usize, usize), taps: &[i16; 8], out: &mut [Self]) {
        simd::taps::down(simd::level(), input, size, taps, most::<Self>(), out);
    }
}
