//! The interpolation filters (7.11.3.4) over rows of a block, across or down.
//!
//! - **From samples of 8 bits** the sums stay in 16-bit lanes: every tap is even, so half of
//!   each is used and one bit less is rounded off. The halved taps that add sum to 92 at most
//!   and those that take away to -28, so a sum lies between -7,140 and 23,460.
//! - **From 16-bit numbers,** samples of 10 bits or the rows a filter across left, the sums are
//!   in 32-bit lanes.

use std::array::from_fn;

use crate::util::at;

/// Which samples a filter runs over: rows of `w` samples `stride` apart, the samples of one
/// filter `step` apart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) w: usize,
    pub(crate) stride: usize,
    pub(crate) step: usize,
}

/// A last rounding: `Round2( x, shift )`, less the bias a prediction is held with. The shift
/// is 2 at least.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Last {
    pub(crate) shift: u32,
    pub(crate) bias: i32,
}

/// What the filters read: samples, or the rows a filter across left.
pub(crate) trait Source: Copy {
    /// Filters the rows of `out`, each of `shape.w` numbers, with the `N` taps of `taps` from
    /// tap `FIRST` on; the others are 0. `data` starts at the sample the first of eight taps
    /// is applied to for the first of `out`.
    fn filter<const FIRST: usize, const N: usize>(
        data: &[Self],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    );
}

impl Source for u8 {
    fn filter<const FIRST: usize, const N: usize>(
        data: &[Self],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    ) {
        #[cfg(target_arch = "x86_64")]
        if super::x86::has_sse41() {
            // SAFETY: the function needs SSE4.1, which the processor was just said to have.
            return unsafe {
                super::x86::interp::bytes::<FIRST, N>(data, shape, taps, last, out);
            };
        }
        #[cfg(target_arch = "aarch64")]
        if super::aarch64::has_neon() {
            // SAFETY: the function needs NEON, which the processor was just said to have.
            return unsafe {
                super::aarch64::interp::bytes::<FIRST, N>(data, shape, taps, last, out);
            };
        }
        bytes_twin::<FIRST, N>(data, shape, taps, last, out);
    }
}

impl Source for u16 {
    fn filter<const FIRST: usize, const N: usize>(
        data: &[Self],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    ) {
        words::<Self, FIRST, N>(data, shape, taps, last, out);
    }
}

impl Source for i16 {
    fn filter<const FIRST: usize, const N: usize>(
        data: &[Self],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    ) {
        words::<Self, FIRST, N>(data, shape, taps, last, out);
    }
}

/// A 16-bit number that the filters take as a signed one: a sample of 10 bits, or a row's.
pub(crate) trait Word: Copy + Default + Into<i32> {}
impl Word for u16 {}
impl Word for i16 {}

/// [`Source::filter`] from 16-bit numbers.
fn words<T: Word, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe {
            super::x86::interp::words::<T, FIRST, N>(data, shape, taps, last, out);
        };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe {
            super::aarch64::interp::words::<T, FIRST, N>(data, shape, taps, last, out);
        };
    }
    words_twin::<T, FIRST, N>(data, shape, taps, last, out);
}

/// Where the samples of each tap of row `y` start.
#[inline(always)]
fn lines<T, const FIRST: usize, const N: usize>(data: &[T], shape: Shape, y: usize) -> [&[T]; N] {
    from_fn(|k| {
        let from = y * shape.stride + (FIRST + k) * shape.step;
        data.get(from..).unwrap_or_default()
    })
}

/// [`Source::filter`] from samples of 8 bits, in plain Rust.
pub(crate) fn bytes_twin<const FIRST: usize, const N: usize>(
    data: &[u8],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    /// `L` samples at once.
    #[inline(always)]
    fn rows<const L: usize, const FIRST: usize, const N: usize>(
        data: &[u8],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    ) {
        let taps: [i16; N] = from_fn(|k| at(taps, FIRST + k) >> 1);
        let shift = last.shift - 1;
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            let lines = lines::<_, FIRST, N>(data, shape, y);
            for (x, out) in out.as_chunks_mut::<L>().0.iter_mut().enumerate() {
                let mut sums = [(1i16 << shift) >> 1; L];
                for (line, tap) in lines.iter().zip(taps) {
                    let samples = line.get(x * L..).and_then(|line| line.first_chunk::<L>());
                    for (sum, &s) in sums.iter_mut().zip(samples.into_iter().flatten()) {
                        *sum += tap * i16::from(s);
                    }
                }
                for (out, sum) in out.iter_mut().zip(sums) {
                    *out = (sum >> shift) - last.bias as i16;
                }
            }
        }
    }
    match shape.w {
        2 => rows::<2, FIRST, N>(data, shape, taps, last, out),
        4 => rows::<4, FIRST, N>(data, shape, taps, last, out),
        8 => rows::<8, FIRST, N>(data, shape, taps, last, out),
        16 | 32 | 64 | 128 => rows::<16, FIRST, N>(data, shape, taps, last, out),
        _ => rows::<1, FIRST, N>(data, shape, taps, last, out),
    }
}

/// [`words`] in plain Rust.
pub(crate) fn words_twin<T: Word, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    /// `L` samples at once.
    #[inline(always)]
    fn rows<T: Word, const L: usize, const FIRST: usize, const N: usize>(
        data: &[T],
        shape: Shape,
        taps: &[i16; 8],
        last: Last,
        out: &mut [i16],
    ) {
        let taps: [i32; N] = from_fn(|k| i32::from(at(taps, FIRST + k)));
        let start = ((1 << last.shift) >> 1) - (last.bias << last.shift);
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            let lines = lines::<_, FIRST, N>(data, shape, y);
            for (x, out) in out.as_chunks_mut::<L>().0.iter_mut().enumerate() {
                let mut sums = [start; L];
                for (line, tap) in lines.iter().zip(taps) {
                    let samples = line.get(x * L..).and_then(|line| line.first_chunk::<L>());
                    for (sum, &s) in sums.iter_mut().zip(samples.into_iter().flatten()) {
                        *sum += tap * s.into();
                    }
                }
                for (out, sum) in out.iter_mut().zip(sums) {
                    *out = (sum >> last.shift) as i16;
                }
            }
        }
    }
    match shape.w {
        2 => rows::<T, 2, FIRST, N>(data, shape, taps, last, out),
        4 => rows::<T, 4, FIRST, N>(data, shape, taps, last, out),
        8 => rows::<T, 8, FIRST, N>(data, shape, taps, last, out),
        16 | 32 | 64 | 128 => rows::<T, 16, FIRST, N>(data, shape, taps, last, out),
        _ => rows::<T, 1, FIRST, N>(data, shape, taps, last, out),
    }
}

#[cfg(test)]
mod tests;
