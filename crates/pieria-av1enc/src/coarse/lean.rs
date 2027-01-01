//! The small copies of a plane that holds its samples in their own size, and the means of
//! a block of such samples: what [`Coarse::of`] and [`super::means`] make of a plane of
//! 16-bit samples.

use super::{Coarse, Small};
use crate::lean::Sample;
use crate::lean::sample::Rows;

/// The part of a frame's small copies that one superblock row of its luma plane makes:
/// sixteen rows of the larger and eight of the smaller.
pub(crate) type Part<'a> = (&'a mut [u8], &'a mut [u8]);

impl Coarse {
    /// Small copies of a luma plane of `width` × `rows` samples, whole superblocks, in the
    /// vectors of `self`, to be filled a superblock row at a time ([`Coarse::rows_mut`]).
    pub(crate) fn sized(mut self, width: usize, rows: usize) -> Self {
        let of = |small: &mut Small, by: usize| {
            (small.width, small.height) = (width / by, rows / by);
            small.samples.resize(small.width * small.height, 0);
        };
        of(&mut self.quarter, 4);
        of(&mut self.eighth, 8);
        self.whole = Small::default();
        self
    }

    /// Each superblock row's part of the copies.
    pub(crate) fn rows_mut(&mut self) -> Vec<Part<'_>> {
        let quarter = self
            .quarter
            .samples
            .chunks_mut((16 * self.quarter.width).max(1));
        let eighth = self
            .eighth
            .samples
            .chunks_mut((8 * self.eighth.width).max(1));
        quarter.zip(eighth).collect()
    }
}

/// Fills `part`, a superblock row's part of a frame's small copies, from `luma`, the
/// samples of that row of the frame's luma plane from its first on, `stride` to a row: what
/// [`Coarse::of`] makes of them.
pub(crate) fn fill<T: Sample>(luma: Rows<'_, T>, part: Part<'_>) {
    crate::simd::wider(
        #[inline(always)]
        || fill_plain(luma, part),
    );
}

/// [`fill`], to be compiled for the instructions of its caller.
#[inline(always)]
fn fill_plain<T: Sample>((luma, stride): Rows<'_, T>, part: Part<'_>) {
    let (quarter, eighth) = part;
    let width = quarter.len() / 16;
    let shift = 4 + u32::from(T::DEPTH.saturating_sub(8));
    // Sixteen samples of 10 bits at most fit a sum of 16 bits, which the compiler adds
    // several at a time; a part of a row's columns at a time.
    let mut sums = [0u16; 1 << 10];
    for (y, means) in quarter.chunks_mut(width.max(1)).enumerate() {
        for (part, means) in means.chunks_mut(sums.len()).enumerate() {
            let sums = sums.get_mut(..means.len()).unwrap_or(&mut []);
            sums.fill(0);
            let first = 4 * part * (1 << 10);
            for row in luma.chunks(stride.max(1)).skip(4 * y).take(4) {
                let row = row.get(first..first + 4 * sums.len()).unwrap_or(&[]);
                for (sum, four) in sums.iter_mut().zip(row.as_chunks::<4>().0) {
                    *sum += four.iter().map(|&s| Into::<u16>::into(s)).sum::<u16>();
                }
            }
            for (mean, &sum) in means.iter_mut().zip(&*sums) {
                *mean = (sum >> shift).min(255) as u8;
            }
        }
    }
    for (y, half) in eighth.chunks_mut((width / 2).max(1)).enumerate() {
        let rows = quarter
            .get(2 * y * width..(2 * y + 2) * width)
            .unwrap_or(&[]);
        let (top, bottom) = rows.split_at(rows.len() / 2);
        let pairs = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
        for (mean, (a, b)) in half.iter_mut().zip(pairs) {
            let sum: u16 = a.iter().chain(b).map(|&s| u16::from(s)).sum();
            *mean = (sum / 4) as u8;
        }
    }
}

impl Coarse {
    /// The small copies of `plane`, a frame's luma extended to whole superblocks, as
    /// [`Coarse::of`] makes them, without the copy in bytes, which such a plane is itself.
    pub(crate) fn of_lean<T: Sample>(plane: &crate::lean::Plane<T>) -> Self {
        let (width, rows) = plane.size();
        let mut coarse = Self::default().sized(width, rows);
        for (k, part) in coarse.rows_mut().into_iter().enumerate() {
            fill((plane.from(0, 64 * k as i64), plane.stride()), part);
        }
        coarse
    }
}

impl Small {
    /// The plane at half its size, each sample the mean of four.
    pub(super) fn halved(&self) -> Small {
        let (w, h) = (self.width / 2, self.height / 2);
        let mut half = Small {
            width: w,
            height: h,
            samples: Vec::with_capacity(w * h),
        };
        for y in 0..h {
            let rows = self
                .samples
                .get(2 * y * self.width..(2 * y + 2) * self.width)
                .unwrap_or(&[]);
            let (top, bottom) = rows.split_at(rows.len() / 2);
            let pairs = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
            half.samples.extend(pairs.map(|(a, b)| {
                let sum: u16 = a.iter().chain(b).map(|&s| u16::from(s)).sum();
                (sum / 4) as u8
            }));
        }
        half
    }
}
