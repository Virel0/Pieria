//! A frame's samples: one [`Plane`] for each colour plane, held large enough that a block
//! reaching past the frame's edge is written whole ([`Picture`]).

use pieria_core::{Error, Limits};

/// A sample: a byte at 8 bits, two above.
pub(crate) trait Sample:
    Copy + Default + PartialEq + Send + Sync + std::fmt::Debug + 'static
{
    /// Its value.
    fn get(self) -> i32;
    /// The sample of `value`, which is within the bit depth.
    fn of(value: i32) -> Self;
    /// Adds a row of samples of `bit_depth` bits to `out` as a picture handed on holds
    /// them: bytes, or two bytes each, little endian, in the top bits.
    fn write(row: &[Self], bit_depth: u32, out: &mut Vec<u8>);
}

impl Sample for u8 {
    #[inline(always)]
    fn get(self) -> i32 {
        i32::from(self)
    }

    #[inline(always)]
    fn of(value: i32) -> Self {
        value as u8
    }

    fn write(row: &[Self], _: u32, out: &mut Vec<u8>) {
        out.extend_from_slice(row);
    }
}

impl Sample for u16 {
    #[inline(always)]
    fn get(self) -> i32 {
        i32::from(self)
    }

    #[inline(always)]
    fn of(value: i32) -> Self {
        value as u16
    }

    fn write(row: &[Self], bit_depth: u32, out: &mut Vec<u8>) {
        let up = 16u32.saturating_sub(bit_depth);
        out.extend(row.iter().flat_map(|&s| (s << up).to_le_bytes()));
    }
}

/// One colour plane: rows of `stride` samples.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plane<T> {
    pub(crate) data: Vec<T>,
    pub(crate) stride: usize,
    /// How many rows it holds.
    pub(crate) rows: usize,
}

impl<T: Sample> Plane<T> {
    /// A plane of `stride` by `rows` samples, all 0, within `limits`.
    fn new(stride: usize, rows: usize, limits: &Limits) -> Result<Self, Error> {
        let bytes = (stride as u64)
            .saturating_mul(rows as u64)
            .saturating_mul(size_of::<T>() as u64);
        let count = limits.allocation(bytes, 0)? / size_of::<T>();
        Ok(Self {
            data: vec![T::default(); count],
            stride,
            rows,
        })
    }

    /// `len` samples of row `y` from `x`; fewer, or none, where the plane ends.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[T] {
        let at = y * self.stride + x;
        let end = (at + len).min((y + 1) * self.stride);
        self.data.get(at..end).unwrap_or_default()
    }

    /// The sample at (`x`, `y`); 0 outside the plane.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        self.row(x, y, 1).first().copied().unwrap_or_default()
    }

    /// The rows from `y` on, each from `x`, to write.
    #[inline]
    pub(crate) fn rows_mut(&mut self, x: usize, y: usize) -> impl Iterator<Item = &mut [T]> {
        let stride = self.stride.max(1);
        let from = (y * stride).min(self.data.len());
        let rest = self.data.get_mut(from..).unwrap_or_default();
        rest.chunks_exact_mut(stride)
            .map(move |row| row.get_mut(x..).unwrap_or_default())
    }
}

/// A frame: its three planes, and what a reference slot keeps of it (8.10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Picture<T> {
    pub(crate) planes: [Plane<T>; 3],
    /// `FrameWidth` and `FrameHeight`.
    pub(crate) size: [usize; 2],
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub: [usize; 2],
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
}

impl<T: Sample> Picture<T> {
    /// A frame of `size`, its planes reaching to whole superblocks, within `limits`.
    pub(crate) fn new(
        size: [usize; 2],
        sub: [usize; 2],
        bit_depth: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let [w, h] = size.map(|s| s.next_multiple_of(64));
        let chroma = || Plane::new(w >> sub[0], h >> sub[1], limits);
        Ok(Self {
            planes: [Plane::new(w, h, limits)?, chroma()?, chroma()?],
            size,
            sub,
            bit_depth,
        })
    }

    /// The width and height of `plane` as the frame shows it.
    pub(crate) fn plane_size(&self, plane: usize) -> [usize; 2] {
        if plane == 0 {
            self.size
        } else {
            [
                (self.size[0] + self.sub[0]) >> self.sub[0],
                (self.size[1] + self.sub[1]) >> self.sub[1],
            ]
        }
    }
}
