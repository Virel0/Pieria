//! The samples of a frame's planes: bytes at 8 bits, two bytes each above ([`Sample`]).

use super::Plane;
use crate::inter::taps::Block;
use crate::loopfilter::{self, Pair};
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
    /// Filters across two edges in line (8.8.5).
    fn filter<V: Lanes>(has: V::Has, plane: &mut Plane<Self>, edges: Pair<'_>, bit_depth: u32);
    /// An interpolation filter (8.5.2.4) over a block, one way.
    fn eight_tap(block: Block<'_, Self>, max: i32);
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
        // Sixteen at a time, so that the compiler can use whole registers.
        let (parts, rest) = row.as_chunks::<16>();
        for part in parts {
            let mut bytes = [0; 32];
            for (to, &s) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(part) {
                *to = (s << up).to_le_bytes();
            }
            out.extend_from_slice(&bytes);
        }
        out.extend(rest.iter().flat_map(|&s| (s << up).to_le_bytes()));
    }

    #[inline(always)]
    fn lanes<V: Lanes>(has: V::Has, row: &[Self]) -> V {
        V::from_words(has, &first_eight(row))
    }

    #[inline(always)]
    fn give<V: Lanes>(lanes: V, row: &mut [Self]) {
        put_eight(row, lanes.words());
    }

    #[inline(always)]
    fn filter<V: Lanes>(has: V::Has, plane: &mut Plane<Self>, edges: Pair<'_>, bit_depth: u32) {
        let stride = plane.stride;
        loopfilter::filter_words::<V>(has, &mut plane.data, stride, edges, bit_depth);
    }

    #[inline]
    fn eight_tap(block: Block<'_, Self>, max: i32) {
        crate::simd::eight_tap_wide(block, max);
    }
}
