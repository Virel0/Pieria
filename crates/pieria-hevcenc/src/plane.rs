//! Samples in lines: a picture to encode, and a row of coding tree blocks as it is
//! reconstructed.

use crate::cu::Motion;
use crate::params::Shape;
use crate::pixels::Lines;
use crate::sample::Sample;

/// Luma samples kept to each side of a reconstructed row, repeating its ends, for vectors
/// that point outside the picture.
pub(crate) const PAD: usize = 80;

/// Samples in lines of `stride`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane<T> {
    /// The samples.
    pub(crate) data: Vec<T>,
    /// How many a line has.
    pub(crate) stride: usize,
}

impl<T: Sample> Plane<T> {
    /// A plane of `lines` lines of `stride` samples, all zero.
    pub(crate) fn new(stride: usize, lines: usize) -> Self {
        Self {
            data: vec![T::default(); stride * lines],
            stride,
        }
    }

    /// Line `y`, or nothing past the last.
    #[inline(always)]
    pub(crate) fn line(&self, y: usize) -> &[T] {
        let from = y * self.stride;
        self.data.get(from..from + self.stride).unwrap_or_default()
    }

    /// Line `y` to write to.
    #[inline(always)]
    pub(crate) fn line_mut(&mut self, y: usize) -> &mut [T] {
        let from = y * self.stride;
        self.data
            .get_mut(from..from + self.stride)
            .unwrap_or_default()
    }

    /// The block that starts at (`x`, `y`).
    #[inline(always)]
    pub(crate) fn block(&self, at: [usize; 2]) -> Lines<'_, T> {
        Lines::from(&self.data, self.stride, at)
    }

    /// The lines from `y` on, each from sample `x` on.
    #[inline(always)]
    pub(crate) fn lines_from(&self, x: usize, y: usize) -> impl Iterator<Item = &[T]> {
        let rest = self.data.get(y * self.stride..).unwrap_or_default();
        rest.chunks_exact(self.stride)
            .map(move |line| line.get(x..).unwrap_or_default())
    }

    /// The lines from `y` on to write to, each from sample `x` on.
    #[inline(always)]
    pub(crate) fn lines_from_mut(&mut self, x: usize, y: usize) -> impl Iterator<Item = &mut [T]> {
        let rest = self.data.get_mut(y * self.stride..).unwrap_or_default();
        rest.chunks_exact_mut(self.stride)
            .map(move |line| line.get_mut(x..).unwrap_or_default())
    }
}

/// A picture to encode: luma, Cb and Cr at the coded size, the samples past the size shown
/// repeating the last ones.
#[derive(Debug, Clone)]
pub(crate) struct Source<T> {
    /// The planes.
    pub(crate) planes: [Plane<T>; 3],
}

/// Lines of a picture given, each `stride` bytes after the one before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lines<'a> {
    /// The samples, as [`Sample::read`] takes them.
    pub(crate) bytes: &'a [u8],
    /// The bytes from a line to the next.
    pub(crate) stride: usize,
}

impl<'a> Lines<'a> {
    /// Its lines of `bytes` each.
    fn of(self, bytes: usize) -> impl Iterator<Item = &'a [u8]> {
        self.bytes
            .chunks(self.stride.max(1))
            .map(move |line| line.get(..bytes).unwrap_or_default())
    }

    /// Whether it has `count` lines of `bytes` each.
    pub(crate) fn whole(self, bytes: usize, count: usize) -> bool {
        self.stride >= bytes
            && self.bytes.len() >= (count.max(1) - 1).saturating_mul(self.stride) + bytes
    }
}

/// The Cb and Cr of a picture given.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Colours<'a> {
    /// In turns.
    Pairs(Lines<'a>),
    /// Each alone.
    Planes([Lines<'a>; 2]),
}

impl<T: Sample> Source<T> {
    /// The picture of luma `y` and chroma `uv`, Cb and Cr in turn, as NV12 or P010 hold them
    /// at `shape`'s size, which they are checked to have.
    pub(crate) fn new(shape: &Shape, y: &[u8], uv: &[u8]) -> Self {
        let stride = shape.size[0] * T::BYTES;
        let lines = |bytes| Lines { bytes, stride };
        Self::read(shape, lines(y), Colours::Pairs(lines(uv)))
    }

    /// The picture of `luma` and `chroma`, which are checked to hold `shape`'s size.
    pub(crate) fn read(shape: &Shape, luma: Lines<'_>, chroma: Colours<'_>) -> Self {
        let [width, height] = shape.size;
        let [wide, high] = shape.coded;
        let half = [width / 2, height / 2];
        let mut planes = [
            Plane::new(wide, high),
            Plane::new(wide / 2, high / 2),
            Plane::new(wide / 2, high / 2),
        ];
        let read = |from: &[u8]| T::read(from, shape.depth);
        let alone = |to: &mut Plane<T>, from: Lines<'_>, [width, height]: [usize; 2]| {
            let lines = to.data.chunks_exact_mut(to.stride).take(height);
            for (to, from) in lines.zip(from.of(width * T::BYTES)) {
                for (t, f) in to.iter_mut().zip(from.chunks_exact(T::BYTES)) {
                    *t = read(f);
                }
            }
        };
        let [y, cb, cr] = &mut planes;
        alone(y, luma, shape.size);
        match chroma {
            Colours::Planes([b, r]) => {
                alone(cb, b, half);
                alone(cr, r, half);
            }
            Colours::Pairs(pairs) => {
                let lines = (cb.data.chunks_exact_mut(wide / 2))
                    .zip(cr.data.chunks_exact_mut(wide / 2))
                    .take(height / 2);
                for ((b, r), from) in lines.zip(pairs.of(width * T::BYTES)) {
                    for ((b, r), f) in b.iter_mut().zip(r).zip(from.chunks_exact(2 * T::BYTES)) {
                        *b = read(f);
                        *r = read(f.get(T::BYTES..).unwrap_or_default());
                    }
                }
            }
        }
        for (plane, [width, height]) in planes.iter_mut().zip([shape.size, half, half]) {
            extend(plane, width, height);
        }
        Self { planes }
    }
}

/// Repeats the last of `plane`'s first `width` samples of each line to the line's end, and
/// the last of its first `height` lines down to the plane's.
fn extend<T: Sample>(plane: &mut Plane<T>, width: usize, height: usize) {
    let stride = plane.stride;
    for line in plane.data.chunks_exact_mut(stride).take(height) {
        let (kept, rest) = line.split_at_mut(width.min(stride));
        if let Some(&last) = kept.last() {
            rest.fill(last);
        }
    }
    if height == 0 || plane.data.len() < height * stride {
        return;
    }
    let (kept, rest) = plane.data.split_at_mut(height * stride);
    if let Some(last) = kept.chunks_exact(stride).last() {
        for line in rest.chunks_exact_mut(stride) {
            line.copy_from_slice(last);
        }
    }
}

/// A row of coding tree blocks as it is reconstructed: for each plane the row's lines after
/// the last line of the row above, each with [`PAD`] samples (half as many of chroma) before
/// and after the picture's; and its motion.
#[derive(Debug, Clone)]
pub(crate) struct Strip<T> {
    /// Luma, Cb and Cr.
    pub(crate) planes: [Plane<T>; 3],
    /// The motion of the block at the first of each 16x16 samples, line by line, for later
    /// pictures to predict theirs from: none for an intra block.
    pub(crate) motion: Vec<Motion>,
}

impl<T: Sample> Strip<T> {
    /// A strip for a row of `shape`.
    pub(crate) fn new(shape: &Shape) -> Self {
        let (wide, high) = (shape.coded[0], 1 << shape.ctu_log2);
        Self {
            planes: [
                Plane::new(wide + 2 * PAD, high + 1),
                Plane::new(wide / 2 + PAD, high / 2 + 1),
                Plane::new(wide / 2 + PAD, high / 2 + 1),
            ],
            motion: Vec::new(),
        }
    }

    /// How many samples come before the picture's in a line of plane `p`.
    #[inline(always)]
    pub(crate) fn pad(p: usize) -> usize {
        if p == 0 { PAD } else { PAD / 2 }
    }

    /// Takes the last line of the row `above`, deblocked, in place of what it was before.
    pub(crate) fn follow(&mut self, above: &Self) {
        for (plane, above) in self.planes.iter_mut().zip(&above.planes) {
            let last = above.data.chunks_exact(above.stride).last();
            if let (Some(last), Some(to)) = (last, plane.data.get_mut(..above.stride)) {
                to.copy_from_slice(last);
            }
        }
    }

    /// Repeats each line's first and last picture samples through its padding.
    pub(crate) fn pad_out(&mut self) {
        for (p, plane) in self.planes.iter_mut().enumerate() {
            let pad = Self::pad(p);
            let stride = plane.stride;
            for line in plane.data.chunks_exact_mut(stride) {
                let (before, rest) = line.split_at_mut(pad);
                let Some(&first) = rest.first() else {
                    continue;
                };
                before.fill(first);
                let (kept, after) = rest.split_at_mut(stride - 2 * pad);
                if let Some(&last) = kept.last() {
                    after.fill(last);
                }
            }
        }
    }
}
