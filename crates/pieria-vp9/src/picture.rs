//! A frame's samples: the rows a frame being decoded works on ([`Picture`]), held wide
//! enough that a block reaching past the frame's edge is written whole, and the frame as
//! others read it ([`Shared`]), a row of superblocks at a time as each is final.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use pieria_core::{Error, Limits};

use crate::inter::taps::Block;
use crate::simd::Lanes;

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
    /// The first eight samples of `row` as lanes; zeros where it ends.
    fn lanes<V: Lanes>(has: V::Has, row: &[Self]) -> V;
    /// Writes lanes to `row`, as far as it goes.
    fn give<V: Lanes>(lanes: V, row: &mut [Self]);
    /// An interpolation filter (8.5.2.4) over a block, one way.
    #[inline]
    fn eight_tap(block: Block<'_, Self>, max: i32) {
        crate::inter::taps::by_rows(block, max);
    }
}

/// The first eight of `row`, zeros where it ends.
#[inline(always)]
pub(crate) fn first_eight<T: Copy + Default>(row: &[T]) -> [T; 8] {
    if let Some(all) = row.first_chunk() {
        return *all;
    }
    let mut some = [T::default(); 8];
    some.iter_mut().zip(row).for_each(|(to, &s)| *to = s);
    some
}

/// Writes `from` to `row`, as far as it goes.
#[inline(always)]
pub(crate) fn put_eight<T: Copy>(row: &mut [T], from: [T; 8]) {
    if let Some(all) = row.first_chunk_mut() {
        *all = from;
    } else {
        row.iter_mut().zip(from).for_each(|(to, s)| *to = s);
    }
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

    #[inline(always)]
    fn lanes<V: Lanes>(has: V::Has, row: &[Self]) -> V {
        V::from_bytes(has, &first_eight(row))
    }

    #[inline(always)]
    fn give<V: Lanes>(lanes: V, row: &mut [Self]) {
        put_eight(row, lanes.bytes());
    }

    #[inline]
    fn eight_tap(block: Block<'_, Self>, _: i32) {
        crate::simd::eight_tap(block);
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

    #[inline(always)]
    fn lanes<V: Lanes>(has: V::Has, row: &[Self]) -> V {
        V::from_words(has, &first_eight(row))
    }

    #[inline(always)]
    fn give<V: Lanes>(lanes: V, row: &mut [Self]) {
        put_eight(row, lanes.words());
    }
}

/// Some rows of a colour plane, `stride` samples each: the rows a frame being decoded is
/// working on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plane<T> {
    pub(crate) data: Vec<T>,
    pub(crate) stride: usize,
    /// The first row it holds.
    pub(crate) first: usize,
    /// How many rows a row of superblocks is.
    band: usize,
    /// A row as it was before the loop filter ran over it, and which one: the last row of
    /// the row of superblocks above the one being reconstructed, which is predicted from it.
    kept: Vec<T>,
    kept_row: usize,
}

impl<T: Sample> Plane<T> {
    /// Where the sample at (`x`, `y`) is in `data`, if the plane holds its row.
    #[inline]
    pub(crate) fn place(&self, x: usize, y: usize) -> Option<usize> {
        Some(y.checked_sub(self.first)? * self.stride + x)
    }

    /// `len` samples of row `y` from `x`; fewer, or none, where the plane ends.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[T] {
        let Some(at) = self.place(x, y) else {
            return &[];
        };
        let end = (at + len).min(at - x + self.stride);
        self.data.get(at..end).unwrap_or_default()
    }

    /// Row `y` as intra prediction reads it: before the loop filter.
    #[inline]
    pub(crate) fn unfiltered(&self, y: usize) -> &[T] {
        if y == self.kept_row {
            &self.kept
        } else {
            self.row(0, y, self.stride)
        }
    }

    /// The sample at (`x`, `y`); 0 outside the plane.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        self.row(x, y, 1).first().copied().unwrap_or_default()
    }

    /// The samples from (`x`, `y`) on, to write.
    #[inline]
    pub(crate) fn rest_mut(&mut self, x: usize, y: usize) -> &mut [T] {
        let at = self.place(x, y).unwrap_or(usize::MAX);
        self.data.get_mut(at..).unwrap_or_default()
    }

    /// The rows from `y` on, each from `x`, to write.
    #[inline]
    pub(crate) fn rows_mut(&mut self, x: usize, y: usize) -> impl Iterator<Item = &mut [T]> {
        let stride = self.stride.max(1);
        let rest = self.rest_mut(0, y);
        rest.chunks_exact_mut(stride)
            .map(move |row| row.get_mut(x..).unwrap_or_default())
    }
}

/// The rows of a frame being decoded that aren't final yet: a few rows of superblocks of
/// each plane, which move down the frame as its first ones are finished and handed to the
/// frame's [`Shared`] picture.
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

/// How many rows of superblocks a frame being decoded works on at once: the one being
/// reconstructed and filtered, and the one above it, whose last lines that filter changes.
pub(crate) const BANDS: usize = 2;

impl<T: Sample> Picture<T> {
    /// The working rows of a frame like `shared`, at its top.
    pub(crate) fn over(shared: &Shared<T>) -> Self {
        let plane = |bands: &Bands<T>| Plane {
            data: vec![T::default(); bands.stride * bands.rows * BANDS],
            stride: bands.stride,
            first: 0,
            band: bands.rows,
            kept: Vec::new(),
            kept_row: usize::MAX,
        };
        let [luma, u, v] = &shared.planes;
        Self {
            planes: [plane(luma), plane(u), plane(v)],
            size: shared.size,
            sub: shared.sub,
            bit_depth: shared.bit_depth,
        }
    }

    /// Keeps the last row of row `band` of superblocks as it is now, before the loop filter
    /// runs over it, for the row of superblocks below to be predicted from.
    pub(crate) fn keep_last(&mut self, band: usize) {
        for plane in &mut self.planes {
            let y = (band + 1) * plane.band - 1;
            let Some(at) = plane.place(0, y) else {
                continue;
            };
            plane.kept.clear();
            let row = plane.data.get(at..at + plane.stride).unwrap_or_default();
            plane.kept.extend_from_slice(row);
            plane.kept_row = y;
        }
    }

    /// Hands the first row of superblocks held to `shared` as its row `band`, final, and
    /// moves on by one.
    pub(crate) fn publish(&mut self, shared: &Shared<T>, band: usize) {
        let mut planes = [Vec::new(), Vec::new(), Vec::new()];
        let both = self.planes.iter_mut().zip(&shared.planes);
        for (done, (plane, bands)) in planes.iter_mut().zip(both) {
            let len = bands.stride * bands.rows;
            *done = plane.data.get(..len).unwrap_or_default().to_vec();
            plane.data.copy_within(len.., 0);
            plane.first += bands.rows;
        }
        shared.publish(band, planes);
    }
}

/// The rows of superblocks of one plane of a finished frame, or of one being decoded as
/// far as they are final.
#[derive(Debug, Default)]
pub(crate) struct Bands<T> {
    bands: Vec<OnceLock<Vec<T>>>,
    pub(crate) stride: usize,
    /// How many rows of samples one holds.
    pub(crate) rows: usize,
}

impl<T: Sample> Bands<T> {
    /// The samples of row `y` from `x` to the row's end, and how many rows from `y` on lie
    /// in the same run of memory; nothing where the row isn't final yet.
    #[inline]
    pub(crate) fn from(&self, x: usize, y: usize) -> (&[T], usize) {
        let rows = self.rows.max(1);
        let band = self.bands.get(y / rows).and_then(OnceLock::get);
        let at = (y % rows) * self.stride + x;
        (
            band.and_then(|b| b.get(at..)).unwrap_or_default(),
            rows - y % rows,
        )
    }

    /// `len` samples of row `y` from `x`; fewer, or none, where the plane ends.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[T] {
        let (from, _) = self.from(x, y);
        from.get(..len.min(self.stride.saturating_sub(x)))
            .unwrap_or_default()
    }
}

/// A frame as the frames predicted from it and the output read it: each row of
/// superblocks set once, when it is final, so that a frame decoded on another thread can
/// predict from the rows above while the rows below are still being decoded.
#[derive(Debug, Default)]
pub(crate) struct Shared<T> {
    pub(crate) planes: [Bands<T>; 3],
    /// `FrameWidth` and `FrameHeight`.
    pub(crate) size: [usize; 2],
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub: [usize; 2],
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    /// How many rows of superblocks are final, and what wakes those waiting for more.
    done: Mutex<usize>,
    more: Condvar,
    /// The same count, to read without the lock: most rows asked for are final already.
    seen: AtomicUsize,
}

impl<T: Sample> Shared<T> {
    /// A frame of `size` with no row final yet, its planes reaching to whole superblocks,
    /// within `limits`.
    pub(crate) fn new(
        size: [usize; 2],
        sub: [usize; 2],
        bit_depth: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let [w, h] = size.map(|s| s.next_multiple_of(64));
        let bytes = (w as u64)
            .saturating_mul(h as u64)
            .saturating_mul(size_of::<T>() as u64);
        limits.allocation(bytes, 0)?;
        let count = h / 64;
        let bands = |stride: usize, rows: usize| Bands {
            bands: (0..count).map(|_| OnceLock::new()).collect(),
            stride,
            rows,
        };
        let chroma = || bands(w >> sub[0], 64 >> sub[1]);
        Ok(Self {
            planes: [bands(w, 64), chroma(), chroma()],
            size,
            sub,
            bit_depth,
            done: Mutex::new(0),
            more: Condvar::new(),
            seen: AtomicUsize::new(0),
        })
    }

    /// How many rows of superblocks the frame has.
    pub(crate) fn bands(&self) -> usize {
        self.planes[0].bands.len()
    }

    /// Sets row `band` of superblocks, which is the next one, to `planes`.
    pub(crate) fn publish(&self, band: usize, planes: [Vec<T>; 3]) {
        for (bands, plane) in self.planes.iter().zip(planes) {
            if let Some(slot) = bands.bands.get(band) {
                // Set once: a second row for the same place is dropped.
                let _ = slot.set(plane);
            }
        }
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        *done = (*done).max(band + 1);
        self.seen.store(*done, Ordering::Release);
        self.more.notify_all();
    }

    /// Sets every row not final yet to zeros: what a frame that stopped short leaves.
    pub(crate) fn finish(&self) {
        let from = *self.done.lock().unwrap_or_else(PoisonError::into_inner);
        for band in from..self.bands() {
            let zeros = self
                .planes
                .each_ref()
                .map(|p| vec![T::default(); p.stride * p.rows]);
            self.publish(band, zeros);
        }
    }

    /// Waits until row `band` of superblocks is final, or the last one where the frame has
    /// fewer.
    pub(crate) fn wait(&self, band: usize) {
        let needed = (band + 1).min(self.bands());
        if self.seen.load(Ordering::Acquire) >= needed {
            return;
        }
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < needed {
            done = self.more.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether every row is final.
    pub(crate) fn is_done(&self) -> bool {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) >= self.bands()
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
