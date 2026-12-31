//! The small copies of a plane that holds its samples in their own size, and the means of
//! a block of such samples: what [`Coarse::of`] and [`super::means`] make of a plane of
//! 16-bit samples.

use super::{Coarse, Means, Small};
use crate::lean::Sample;
use crate::lean::sample::Rows;

/// The means of squares of `step` × `step` samples, 4 or 8, of the block of 64 × 64 that
/// `block` holds, scaled to 8 bits.
pub(crate) fn means_of<T: Sample>(block: Rows<'_, T>, step: usize) -> Means {
    match step {
        4 => means_by::<T, 4>(block),
        8 => means_by::<T, 8>(block),
        _ => Vec::new(),
    }
}

/// [`means_of`] of squares of `STEP` × `STEP` samples.
fn means_by<T: Sample, const STEP: usize>((samples, stride): Rows<'_, T>) -> Means {
    let n = 64 / STEP;
    let shift = (STEP * STEP).ilog2() + u32::from(T::DEPTH.saturating_sub(8));
    let mut sums = vec![0u32; n * n];
    for (i, row) in samples.chunks(stride.max(1)).take(64).enumerate() {
        let row = row.get(..64).unwrap_or(&[]);
        let into = sums.chunks_mut(n).nth(i / STEP).unwrap_or(&mut []);
        for (sum, part) in into.iter_mut().zip(row.as_chunks::<STEP>().0) {
            *sum += part
                .iter()
                .map(|&s| u32::from(Into::<u16>::into(s)))
                .sum::<u32>();
        }
    }
    sums.into_iter()
        .map(|s| (s >> shift).min(255) as u8)
        .collect()
}

impl Coarse {
    /// The small copies of `plane`, a frame's luma extended to whole superblocks, as
    /// [`Coarse::of`] makes them, without the copy in bytes, which such a plane is itself.
    pub(crate) fn of_lean<T: Sample>(plane: &crate::lean::Plane<T>) -> Self {
        let (full, tall) = plane.size();
        let (width, height) = (full / 4, tall / 4);
        let shift = 4 + u32::from(T::DEPTH.saturating_sub(8));
        let mut quarter = Small {
            width,
            height,
            samples: Vec::with_capacity(width * height),
        };
        let mut sums = vec![0u16; width];
        for y in 0..height {
            sums.fill(0);
            for i in 0..4 {
                let row = plane.from(0, (y * 4 + i) as i64);
                let row = row.get(..width * 4).unwrap_or(&[]);
                for (sum, part) in sums.iter_mut().zip(row.as_chunks::<4>().0) {
                    *sum += part.iter().map(|&s| Into::<u16>::into(s)).sum::<u16>();
                }
            }
            let means = sums.iter().map(|&s| (s >> shift).min(255) as u8);
            quarter.samples.extend(means);
        }
        let eighth = quarter.halved();
        Self {
            quarter,
            eighth,
            whole: Small::default(),
        }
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
