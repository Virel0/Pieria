//! The picture a frame codes, a superblock row of it at a time: each row is copied into
//! samples of the planes' own size by the first thread that reads it, extended to whole
//! superblocks, and checked against the bit depth on the way.

use std::sync::{Mutex, OnceLock};

use super::sample::{Rows, Sample, most};

/// A superblock row of the picture: each plane's rows, as wide as the frame's whole
/// superblocks.
#[derive(Debug, Default)]
pub(crate) struct Row<T> {
    planes: [Vec<T>; 3],
    /// The row's first luma row.
    top: usize,
    /// How wide the luma plane is.
    across: usize,
}

impl<T: Sample> Row<T> {
    /// The samples of `plane` from column `x` of the frame's row `y` on, which the row
    /// must hold, and how far apart rows start.
    #[inline]
    pub(crate) fn from(&self, plane: usize, x: usize, y: usize) -> Rows<'_, T> {
        let sub = plane.min(1);
        let stride = self.across >> sub;
        let at = y
            .wrapping_sub(self.top >> sub)
            .wrapping_mul(stride)
            .wrapping_add(x);
        let samples = self.planes.get(plane).and_then(|p| p.get(at..));
        (samples.unwrap_or(&[]), stride)
    }
}

/// The picture, its rows made as they are asked for.
#[derive(Debug)]
pub(crate) struct Source<'a, T> {
    /// The picture's planes, by rows, and each one's width and height.
    planes: [&'a [u16]; 3],
    sizes: [(usize, usize); 3],
    /// The luma plane's width in whole superblocks.
    across: usize,
    /// Each superblock row; none for one that holds a sample past the bit depth.
    rows: Vec<OnceLock<Option<Row<T>>>>,
    /// Rows of earlier frames, to be filled again.
    spare: &'a Mutex<Vec<Row<T>>>,
}

impl<'a, T: Sample> Source<'a, T> {
    /// The picture `planes`, each of the width and height `sizes` gives, as `down`
    /// superblock rows `across` luma samples wide, taking its rows' vectors from `spare`.
    pub(crate) fn new(
        planes: [&'a [u16]; 3],
        sizes: [(usize, usize); 3],
        (down, across): (usize, usize),
        spare: &'a Mutex<Vec<Row<T>>>,
    ) -> Self {
        Self {
            planes,
            sizes,
            across,
            rows: (0..down).map(|_| OnceLock::new()).collect(),
            spare,
        }
    }

    /// Superblock row `k`; none past the picture, or if the row holds a sample past the
    /// bit depth.
    pub(crate) fn row(&self, k: usize) -> Option<&Row<T>> {
        self.rows.get(k)?.get_or_init(|| self.make(k)).as_ref()
    }

    /// Whether a row asked for so far held a sample past the bit depth.
    pub(crate) fn invalid(&self) -> bool {
        self.rows.iter().any(|row| matches!(row.get(), Some(None)))
    }

    /// Gives the rows' vectors back for a later frame.
    pub(crate) fn finish(self) {
        if let Ok(mut spare) = self.spare.lock() {
            let rows = self.rows.into_iter().filter_map(OnceLock::into_inner);
            spare.extend(rows.flatten());
        }
    }

    /// Row `k` copied from the picture: past its right and bottom edges, its last column
    /// and row again.
    fn make(&self, k: usize) -> Option<Row<T>> {
        let mut row = self.spare.lock().ok().and_then(|mut spare| spare.pop());
        let row = row.get_or_insert_with(Row::default);
        (row.top, row.across) = (k * 64, self.across);
        let mut fine = true;
        for (plane, into) in row.planes.iter_mut().enumerate() {
            let sub = plane.min(1);
            let (width, tall) = (self.across >> sub, 64 >> sub);
            let (Some(samples), Some(&(w, h))) = (self.planes.get(plane), self.sizes.get(plane))
            else {
                return None;
            };
            into.resize(width * tall, T::default());
            for (i, line) in into.chunks_mut(width.max(1)).enumerate() {
                let from = (((k * 64) >> sub) + i).min(h.saturating_sub(1)) * w;
                let shown = samples.get(from..from + w).unwrap_or(&[]);
                fine &= copy(shown, line);
            }
        }
        fine.then(|| std::mem::take(row))
    }
}

/// Copies `shown` into `line`, its last sample again past its end; and whether every
/// sample fits the depth.
fn copy<T: Sample>(shown: &[u16], line: &mut [T]) -> bool {
    let (inside, past) = line.split_at_mut(shown.len().min(line.len()));
    let mut all = 0u16;
    for (d, &s) in inside.iter_mut().zip(shown) {
        all |= s;
        *d = T::of(s);
    }
    past.fill(inside.last().copied().unwrap_or_default());
    // A sample past the depth sets a bit that none within it has.
    all <= most::<T>()
}

#[cfg(test)]
mod tests {
    use super::Source;
    use std::sync::Mutex;

    #[test]
    fn rows_repeat_the_picture_past_its_edges_and_refuse_samples_past_the_depth() {
        // 70 × 66 luma: two superblock rows of 128 samples.
        let y: Vec<u16> = (0..70 * 66).map(|i| (i % 251) as u16).collect();
        let mut u: Vec<u16> = (0..35 * 33).map(|i| (i % 199) as u16).collect();
        let v = u.clone();
        let sizes = [(70, 66), (35, 33), (35, 33)];
        let spare = Mutex::new(Vec::new());
        let source = Source::<u8>::new([&y, &u, &v], sizes, (2, 128), &spare);
        for k in 0..2 {
            let row = source.row(k).unwrap();
            for plane in 0..3 {
                let (sub, from) = (plane.min(1), [&y, &u, &v][plane]);
                let (w, h) = sizes[plane];
                for yy in (64 * k) >> sub..(64 * k + 64) >> sub {
                    let (samples, stride) = row.from(plane, 0, yy);
                    assert_eq!(stride, 128 >> sub);
                    for x in 0..128 >> sub {
                        let shown = from[yy.min(h - 1) * w + x.min(w - 1)];
                        assert_eq!(u16::from(samples[x]), shown, "{plane} {x} {yy}");
                    }
                }
            }
        }
        assert!(source.row(2).is_none() && !source.invalid());
        source.finish();
        assert_eq!(spare.lock().unwrap().len(), 2);
        // A sample of 256 in the second row of the chroma plane's second superblock row.
        u[35 * 32 + 3] = 256;
        let source = Source::<u8>::new([&y, &u, &v], sizes, (2, 128), &spare);
        assert!(source.row(0).is_some() && source.row(1).is_none() && source.invalid());
        let ten = Source::<u16>::new([&y, &u, &v], sizes, (2, 128), spare_of());
        assert!(ten.row(1).is_some());
    }

    fn spare_of() -> &'static Mutex<Vec<super::Row<u16>>> {
        Box::leak(Box::new(Mutex::new(Vec::new())))
    }
}
