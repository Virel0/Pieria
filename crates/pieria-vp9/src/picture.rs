//! A frame's samples: the rows a frame being decoded works on ([`Picture`]), held wide
//! enough that a block reaching past the frame's edge is written whole, and the frame as
//! others read it ([`Shared`]), a row of superblocks at a time as each is final.

pub(crate) mod shared;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use pieria_core::{Error, Limits};

use crate::inter::taps::Block;
use crate::loopfilter::{self, Pair};
use crate::simd::Lanes;
use shared::Rest;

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
    /// Filters across two edges in line (8.8.5).
    #[inline(always)]
    fn filter<V: Lanes>(has: V::Has, plane: &mut Plane<Self>, edges: Pair<'_>, bit_depth: u32) {
        loopfilter::filter_words::<Self, V>(has, plane, edges, bit_depth);
    }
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

    #[inline(always)]
    fn filter<V: Lanes>(has: V::Has, plane: &mut Plane<Self>, edges: Pair<'_>, _: u32) {
        let stride = plane.stride;
        loopfilter::filter_bytes::<V>(has, &mut plane.data, stride, edges);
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

/// How many rows above a row of superblocks its loop filter may read and change: what
/// stays with the thread decoding a frame when the rest of the row above is handed on.
pub(crate) const LEAD: usize = 8;

/// A colour plane of a frame being decoded, `stride` samples a row: the rows not handed on
/// yet, which the thread decoding the frame reads and writes where they lie.
#[derive(Debug, Default)]
pub(crate) struct Plane<T> {
    pub(crate) data: Rest<T>,
    pub(crate) stride: usize,
    /// The first row it holds: how many are handed on.
    pub(crate) first: usize,
    /// How many rows a row of superblocks is, and the plane has.
    band: usize,
    rows: usize,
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

    /// The rows from `y` on, each from `x`.
    #[inline]
    pub(crate) fn lines(&self, x: usize, y: usize) -> impl Iterator<Item = &[T]> {
        let from = self.place(x, y).unwrap_or(usize::MAX);
        let rest = self.data.get(from..).unwrap_or_default();
        rest.chunks(self.stride.max(1))
    }

    /// A plane of its own in `buffer`, no row handed on.
    #[cfg(test)]
    pub(crate) fn of(buffer: Vec<T>, stride: usize) -> Self {
        Self {
            rows: buffer.len() / stride,
            data: Rest::from(buffer),
            stride,
            kept_row: usize::MAX,
            ..Self::default()
        }
    }

    /// The sample at (`x`, `y`); 0 outside the plane.
    #[cfg(test)]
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

    /// Hands on the rows before `row`: they are final.
    fn hand_on(&mut self, row: usize) {
        let row = row.clamp(self.first, self.rows);
        self.data.hand_on((row - self.first) * self.stride);
        self.first = row;
    }
}

/// A frame being decoded, as the thread decoding it holds it: of each plane the rows that
/// aren't final yet, in the frame's own memory. Rows are handed to the frame's [`Shared`]
/// end from the top as they become final.
#[derive(Debug, Default)]
pub(crate) struct Picture<T> {
    pub(crate) planes: [Plane<T>; 3],
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub: [usize; 2],
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
}

impl<T: Sample> Picture<T> {
    /// The rows of `shared` to decode: all of them, the first time it is asked.
    pub(crate) fn over(shared: &Shared<T>) -> Self {
        let rests = shared
            .unwritten
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let [a, b, c] = rests.unwrap_or_default();
        let plane = |done: &Done<T>, data: Rest<T>| Plane {
            rows: data.len() / done.stride.max(1),
            data,
            stride: done.stride,
            first: 0,
            band: done.rows,
            kept: Vec::new(),
            kept_row: usize::MAX,
        };
        let [luma, u, v] = &shared.planes;
        Self {
            planes: [plane(luma, a), plane(u, b), plane(v, c)],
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

    /// Hands on what is final once row `band` of superblocks is reconstructed and filtered:
    /// all but its last [`LEAD`] rows, which the filter of the row below may change, or
    /// all of it if it is the `last`.
    pub(crate) fn advance(&mut self, shared: &Shared<T>, band: usize, last: bool) {
        for plane in &mut self.planes {
            let end = (band + 1) * plane.band;
            plane.hand_on(if last {
                usize::MAX
            } else {
                end.saturating_sub(LEAD)
            });
        }
        shared.reached(if last { usize::MAX } else { band + 1 });
    }

    /// Makes every row final, those not handed on as zeros: what a frame that stopped
    /// short leaves, and nothing for one that didn't.
    pub(crate) fn finish(&mut self, shared: &Shared<T>) {
        for plane in &mut self.planes {
            plane.data.fill(T::default());
            plane.hand_on(usize::MAX);
        }
        shared.reached(usize::MAX);
    }
}

/// The rows of one plane of a frame that are final: all of a finished frame's, and of one
/// being decoded those handed on so far.
#[derive(Debug)]
pub(crate) struct Done<T> {
    plane: shared::Plane<T>,
    pub(crate) stride: usize,
    /// How many rows of samples a row of superblocks is.
    pub(crate) rows: usize,
}

impl<T: Sample> Done<T> {
    /// The samples that are final from row `y`, `x` on; nothing where the row isn't final
    /// yet.
    #[inline]
    pub(crate) fn rest(&self, x: usize, y: usize) -> &[T] {
        let done = self.plane.done();
        done.get(y * self.stride + x..).unwrap_or_default()
    }

    /// How many rows are final.
    #[cfg(test)]
    fn rows_final(&self) -> usize {
        self.plane.done().len() / self.stride.max(1)
    }

    /// `len` samples of row `y` from `x`; fewer, or none, where the plane ends.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[T] {
        let from = self.rest(x, y);
        from.get(..len.min(self.stride.saturating_sub(x)))
            .unwrap_or_default()
    }
}

/// Buffers of planes no frame holds any more, for the next frames' planes.
#[derive(Debug, Default)]
pub(crate) struct Pool<T>(Arc<Mutex<Vec<Vec<T>>>>);

/// The most buffers a pool keeps: the planes of a dozen frames.
const MOST_POOLED: usize = 36;

impl<T: Sample> Pool<T> {
    /// A buffer of `len` samples, whatever they are: a frame writes every sample of its
    /// planes that is read later.
    fn take(&self, len: usize) -> Vec<T> {
        let mut free = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = free.iter().rposition(|buffer| buffer.len() == len) {
            return free.swap_remove(at);
        }
        // One of a size no longer asked for makes room.
        free.pop();
        drop(free);
        vec![T::default(); len]
    }
}

/// A frame as the frames predicted from it and the output read it: the rows of each plane
/// that are final, so that a frame decoded on another thread can predict from the rows
/// above while the rows below are still being decoded.
#[derive(Debug)]
pub(crate) struct Shared<T> {
    pub(crate) planes: [Done<T>; 3],
    /// `FrameWidth` and `FrameHeight`.
    pub(crate) size: [usize; 2],
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub: [usize; 2],
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    /// How many rows of superblocks the frame has.
    bands: usize,
    /// The rows not final, until the thread that decodes the frame takes them.
    unwritten: Mutex<Option<[Rest<T>; 3]>>,
    /// How many rows of superblocks are reconstructed and filtered, and what wakes those
    /// waiting for more.
    done: Mutex<usize>,
    more: Condvar,
    /// The same count, to read without the lock: most rows asked for are final already.
    seen: AtomicUsize,
    /// Where the planes' buffers go when the frame does.
    pool: Pool<T>,
}

impl<T: Sample> Shared<T> {
    /// A frame of `size` with no row final yet, its planes reaching to whole superblocks,
    /// within `limits`, in buffers from `pool`.
    pub(crate) fn new(
        size: [usize; 2],
        sub: [usize; 2],
        bit_depth: u32,
        (limits, pool): (&Limits, &Pool<T>),
    ) -> Result<Self, Error> {
        let [w, h] = size.map(|s| s.next_multiple_of(64));
        let bytes = (w as u64)
            .saturating_mul(h as u64)
            .saturating_mul(size_of::<T>() as u64);
        limits.allocation(bytes, 0)?;
        let plane = |stride: usize, band: usize| {
            let (plane, rest) = shared::split(pool.take(stride * band * (h / 64)));
            let done = Done {
                plane,
                stride,
                rows: band,
            };
            (done, rest)
        };
        let chroma = || plane(w >> sub[0], 64 >> sub[1]);
        let ((luma, a), (u, b), (v, c)) = (plane(w, 64), chroma(), chroma());
        Ok(Self {
            planes: [luma, u, v],
            size,
            sub,
            bit_depth,
            bands: h / 64,
            unwritten: Mutex::new(Some([a, b, c])),
            done: Mutex::new(0),
            more: Condvar::new(),
            seen: AtomicUsize::new(0),
            pool: Pool(Arc::clone(&pool.0)),
        })
    }

    /// How many rows of superblocks the frame has.
    pub(crate) fn bands(&self) -> usize {
        self.bands
    }

    /// Says that the first `bands` rows of superblocks are reconstructed and filtered, and
    /// their rows of samples handed on.
    fn reached(&self, bands: usize) {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        *done = (*done).max(bands.min(self.bands));
        self.seen.store(*done, Ordering::Release);
        self.more.notify_all();
    }

    /// Waits until row `row` of samples of a plane whose rows of superblocks are `band`
    /// rows each is final.
    pub(crate) fn wait(&self, row: usize, band: usize) {
        // A row of superblocks done leaves its last rows to the filter of the next.
        // Most rows asked for are final already, which is found with no division.
        let seen = self.seen.load(Ordering::Acquire);
        if seen >= self.bands || seen.saturating_mul(band) > row.saturating_add(LEAD) {
            return;
        }
        let needed = ((row.saturating_add(LEAD)) / band.max(1))
            .saturating_add(1)
            .min(self.bands);
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < needed {
            done = self.more.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Whether every row is final.
    pub(crate) fn is_done(&self) -> bool {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) >= self.bands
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

impl<T> Drop for Shared<T> {
    /// Gives the planes' buffers back for the next frames'.
    fn drop(&mut self) {
        // The other end of each plane, if no thread took it.
        drop(
            self.unwritten
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let pool = Arc::clone(&self.pool.0);
        let mut free = pool.lock().unwrap_or_else(PoisonError::into_inner);
        for done in &mut self.planes {
            let (plane, _) = shared::split(Vec::new());
            let buffer = std::mem::replace(&mut done.plane, plane).into_vec();
            if let Some(buffer) = buffer.filter(|b| !b.is_empty())
                && free.len() < MOST_POOLED
            {
                free.push(buffer);
            }
        }
    }
}

#[cfg(test)]
mod tests;
