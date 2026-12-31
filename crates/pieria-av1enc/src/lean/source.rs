//! The picture a frame codes, a superblock of it at a time: each is copied into samples of
//! the planes' own size by the first thread that reads it, extended past the picture's
//! edges, and checked against the bit depth on the way. A thread that searches a
//! superblock waits for no other to copy a part of the picture that it doesn't read.

use std::sync::{Mutex, OnceLock};

use super::sample::{Rows, Sample, most};

/// A superblock of the picture: 64 × 64 luma samples, then each chroma plane's 32 × 32.
#[derive(Debug, Default)]
pub(crate) struct Square<T> {
    samples: Vec<T>,
    /// Its first luma column and row.
    left: usize,
    top: usize,
    /// The means of its luma samples by squares of 4 × 4 and of 8 × 8, at 8 bits, by rows:
    /// what the coarse search looks for.
    means: Means,
}

/// A superblock's means of 4 × 4 samples, 16 a row, and of 8 × 8, 8 a row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Means {
    /// Of 4 × 4.
    pub(crate) quarter: [u8; 256],
    /// Of 8 × 8.
    pub(crate) eighth: [u8; 64],
}

impl Default for Means {
    fn default() -> Self {
        Self {
            quarter: [0; 256],
            eighth: [0; 64],
        }
    }
}

impl Means {
    /// The means of the 64 × 64 samples `luma`, by rows: what `crate::coarse`'s give.
    fn of<T: Sample>(luma: &[T]) -> Self {
        let mut means = Self::default();
        let shift = u32::from(T::DEPTH.saturating_sub(8));
        // The sums of 4 × 4 samples, a row of sixteen for each four rows of samples: of 10
        // bits at most, sixteen fit 16 bits, and the four of a square of 8 × 8 do too.
        let mut sums = [[0u16; 16]; 16];
        for (sums, rows) in sums.iter_mut().zip(luma.chunks(4 * 64)) {
            for row in rows.chunks(64) {
                for (sum, four) in sums.iter_mut().zip(row.as_chunks::<4>().0) {
                    *sum += four.iter().map(|&s| Into::<u16>::into(s)).sum::<u16>();
                }
            }
        }
        for (mean, sum) in means.quarter.iter_mut().zip(sums.as_flattened()) {
            *mean = (sum >> (4 + shift)).min(255) as u8;
        }
        let pairs = sums.as_chunks::<2>().0;
        for (line, [upper, lower]) in means.eighth.chunks_mut(8).zip(pairs) {
            let fours = upper
                .as_chunks::<2>()
                .0
                .iter()
                .zip(lower.as_chunks::<2>().0);
            for (mean, (a, b)) in line.iter_mut().zip(fours) {
                let sum = a.iter().chain(b).sum::<u16>();
                *mean = (sum >> (6 + shift)).min(255) as u8;
            }
        }
        means
    }
}

/// Where each plane's samples start in a [`Square`], and one past the last.
const STARTS: [usize; 4] = [0, 64 * 64, 64 * 64 + 32 * 32, 64 * 64 + 2 * 32 * 32];

impl<T: Sample> Square<T> {
    /// The means of its luma samples.
    pub(crate) fn means(&self) -> &Means {
        &self.means
    }

    /// The samples of `plane` from column `x` of the frame's row `y` on, which the
    /// superblock must hold, and how far apart rows start.
    #[inline]
    pub(crate) fn from(&self, plane: usize, x: usize, y: usize) -> Rows<'_, T> {
        let sub = plane.min(1);
        let stride = 64 >> sub;
        let (dx, dy) = (
            x.wrapping_sub(self.left >> sub),
            y.wrapping_sub(self.top >> sub),
        );
        let (Some(&start), Some(&end)) = (STARTS.get(plane), STARTS.get(plane + 1)) else {
            return (&[], stride);
        };
        let samples = self.samples.get(start..end).unwrap_or(&[]);
        let at = dy.wrapping_mul(stride).wrapping_add(dx);
        let held = dx < stride && dy < stride;
        (samples.get(at..).filter(|_| held).unwrap_or(&[]), stride)
    }
}

/// The picture, its superblocks made as they are asked for.
#[derive(Debug)]
pub(crate) struct Source<'a, T> {
    /// The picture's planes, by rows, and each one's width and height.
    planes: [&'a [u16]; 3],
    sizes: [(usize, usize); 3],
    /// How many superblocks a row has.
    across: usize,
    /// Each superblock, by rows; none for one that holds a sample past the bit depth.
    squares: Vec<OnceLock<Option<Square<T>>>>,
    /// Superblocks of earlier frames, to be filled again.
    spare: &'a Mutex<Vec<Square<T>>>,
}

impl<'a, T: Sample> Source<'a, T> {
    /// The picture `planes`, each of the width and height `sizes` gives, as `down` rows of
    /// `across` superblocks, taking their vectors from `spare`.
    pub(crate) fn new(
        planes: [&'a [u16]; 3],
        sizes: [(usize, usize); 3],
        (down, across): (usize, usize),
        spare: &'a Mutex<Vec<Square<T>>>,
    ) -> Self {
        Self {
            planes,
            sizes,
            across,
            squares: (0..down * across).map(|_| OnceLock::new()).collect(),
            spare,
        }
    }

    /// The superblock at row `i`, column `j` of superblocks; none past the picture, or if
    /// it holds a sample past the bit depth.
    pub(crate) fn square(&self, i: usize, j: usize) -> Option<&Square<T>> {
        let at = (j < self.across).then_some(i * self.across + j)?;
        self.squares
            .get(at)?
            .get_or_init(|| self.make(i, j))
            .as_ref()
    }

    /// Whether a superblock asked for so far held a sample past the bit depth.
    pub(crate) fn invalid(&self) -> bool {
        let refused = |square: &OnceLock<_>| matches!(square.get(), Some(None));
        self.squares.iter().any(refused)
    }

    /// Gives the superblocks' vectors back for a later frame.
    pub(crate) fn finish(self) {
        if let Ok(mut spare) = self.spare.lock() {
            let squares = self.squares.into_iter().filter_map(OnceLock::into_inner);
            spare.extend(squares.flatten());
        }
    }

    /// The superblock at `i`, `j` copied from the picture: past its right and bottom
    /// edges, its last column and row again.
    fn make(&self, i: usize, j: usize) -> Option<Square<T>> {
        let mut square = self.spare.lock().ok().and_then(|mut spare| spare.pop());
        let square = square.get_or_insert_with(Square::default);
        (square.left, square.top) = (j * 64, i * 64);
        let [.., all] = STARTS;
        square.samples.resize(all, T::default());
        let mut fine = true;
        for (plane, (samples, &(w, h))) in self.planes.iter().zip(&self.sizes).enumerate() {
            let sub = plane.min(1);
            let (side, x) = (64 >> sub, (j * 64) >> sub);
            let held = *STARTS.get(plane)?..*STARTS.get(plane + 1)?;
            let into = square.samples.get_mut(held)?;
            for (k, line) in into.chunks_mut(side).enumerate() {
                let row = (((i * 64) >> sub) + k).min(h.saturating_sub(1)) * w;
                let shown = samples.get(row..row + w).unwrap_or(&[]);
                fine &= copy(shown, x, line);
            }
        }
        square.means = Means::of(square.samples.get(..64 * 64)?);
        fine.then(|| std::mem::take(square))
    }
}

/// Copies the samples of `shown`, a row of the picture, from column `x` on into `line`,
/// the row's last sample again past its end; and whether every sample copied fits the
/// depth.
fn copy<T: Sample>(shown: &[u16], x: usize, line: &mut [T]) -> bool {
    let from = shown.get(x.min(shown.len())..).unwrap_or(&[]);
    let (inside, past) = line.split_at_mut(from.len().min(line.len()));
    let mut all = 0u16;
    for (d, &s) in inside.iter_mut().zip(from) {
        all |= s;
        *d = T::of(s);
    }
    let last = shown.last().copied().unwrap_or(0);
    all |= if past.is_empty() { 0 } else { last };
    past.fill(T::of(last));
    // A sample past the depth sets a bit that none within it has.
    all <= most::<T>()
}

#[cfg(test)]
mod tests {
    use super::Source;
    use std::sync::Mutex;

    #[test]
    fn superblocks_repeat_the_picture_past_its_edges_and_refuse_samples_past_the_depth() {
        // 70 × 66 luma: two rows of two superblocks.
        let y: Vec<u16> = (0..70 * 66).map(|i| (i % 251) as u16).collect();
        let mut u: Vec<u16> = (0..35 * 33).map(|i| (i % 199) as u16).collect();
        let v = u.clone();
        let sizes = [(70, 66), (35, 33), (35, 33)];
        let spare = Mutex::new(Vec::new());
        let source = Source::<u8>::new([&y, &u, &v], sizes, (2, 2), &spare);
        for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let square = source.square(i, j).unwrap();
            for plane in 0..3 {
                let (sub, from) = (plane.min(1), [&y, &u, &v][plane]);
                let (w, h) = sizes[plane];
                let side = 64 >> sub;
                for yy in i * side..(i + 1) * side {
                    let (samples, stride) = square.from(plane, j * side, yy);
                    assert_eq!(stride, side);
                    for x in 0..side {
                        let shown = from[yy.min(h - 1) * w + (j * side + x).min(w - 1)];
                        assert_eq!(u16::from(samples[x]), shown, "{plane} {x} {yy}");
                    }
                }
                // Nothing of another superblock.
                assert!(square.from(plane, j * side, (i + 1) * side).0.is_empty());
                assert!(square.from(plane, (j + 1) * side, i * side).0.is_empty());
            }
        }
        assert!(source.square(2, 0).is_none() && source.square(0, 2).is_none());
        assert!(!source.invalid());
        source.finish();
        assert_eq!(spare.lock().unwrap().len(), 4);
        // A sample of 256 in the second row of the chroma plane's second superblock row.
        u[35 * 32 + 3] = 256;
        let source = Source::<u8>::new([&y, &u, &v], sizes, (2, 2), &spare);
        assert!(source.square(0, 0).is_some() && source.square(1, 0).is_none());
        assert!(source.square(1, 1).is_some() && source.invalid());
        let wide = Mutex::new(Vec::new());
        let ten = Source::<u16>::new([&y, &u, &v], sizes, (2, 2), &wide);
        assert!(ten.square(1, 0).is_some());
    }
}
