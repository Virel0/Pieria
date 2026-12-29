//! The interpolation filters with NEON: eight 16-bit numbers at a time, or sixteen bytes.
//!
//! A product goes to its sum in one instruction that widens it, so a sum takes one for each
//! tap and half of a register; plain Rust widens the samples first and multiplies after.

use std::arch::aarch64::{
    int8x16_t, int16x8_t, int32x4_t, uint8x16_t, vcombine_s16, vdupq_n_s8, vdupq_n_s16,
    vdupq_n_s32, vdupq_n_u8, veorq_u8, vget_low_s8, vget_low_s16, vgetq_lane_s16, vld1q_s16,
    vld1q_u8, vmlal_high_n_s16, vmlal_high_s8, vmlal_n_s16, vmlal_s8, vmovn_s32,
    vreinterpretq_s8_u8, vshlq_s16, vshlq_s32, vst1_s16, vst1q_s16, vsubq_s16,
};
use std::array::from_fn;

use super::super::interp::{Last, Shape, Word};
use crate::util::at;

/// The numbers of `from`, which has fewer than `N`, with zeros after them. Kept out of line:
/// as part of the function that loads, the copy was made for whole registers as well.
#[cold]
#[inline(never)]
fn padded<T: Copy + Default, const N: usize>(from: &[T]) -> [T; N] {
    let mut some = [T::default(); N];
    some.iter_mut().zip(from).for_each(|(to, &v)| *to = v);
    some
}

/// The first `N` numbers of `from`, in `some` with zeros after them where it ends before.
#[inline(always)]
fn window<'a, T: Copy + Default, const N: usize>(
    from: &'a [T],
    some: &'a mut [T; N],
) -> &'a [T; N] {
    if let Some(all) = from.first_chunk() {
        return all;
    }
    *some = padded(from);
    some
}

/// Eight 16-bit numbers in a register, as signed ones; zeros where `from` ends.
#[inline]
#[target_feature(enable = "neon")]
fn load_words<T: Word>(from: &[T]) -> int16x8_t {
    const { assert!(size_of::<T>() == 2) };
    if let Some(all) = from.first_chunk::<8>() {
        // SAFETY: the array holds eight numbers of two bytes (`Word` is `u16` or `i16`), the
        // 16 bytes read.
        return unsafe { vld1q_s16(all.as_ptr().cast()) };
    }
    let some: [T; 8] = padded(from);
    // SAFETY: as above.
    unsafe { vld1q_s16(some.as_ptr().cast()) }
}

/// Sixteen bytes in a register; zeros where `from` ends.
#[inline]
#[target_feature(enable = "neon")]
fn load_bytes(from: &[u8]) -> uint8x16_t {
    if let Some(all) = from.first_chunk::<16>() {
        // SAFETY: the array holds the 16 bytes read.
        return unsafe { vld1q_u8(all.as_ptr()) };
    }
    let some: [u8; 16] = padded(from);
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u8(some.as_ptr()) }
}

/// The first lanes of a register into `to`, eight at most. A row of a block four or two
/// across goes in one piece, as one of eight does: copied lane by lane it was a call for
/// every row of the smallest blocks.
#[inline]
#[target_feature(enable = "neon")]
fn store_some(to: &mut [i16], v: int16x8_t) {
    if let Some(all) = to.first_chunk_mut::<8>() {
        // SAFETY: the array holds the 16 bytes written.
        unsafe { vst1q_s16(all.as_mut_ptr(), v) }
    } else if let Ok(four) = <&mut [i16; 4]>::try_from(&mut *to) {
        // SAFETY: the array holds the 8 bytes written.
        unsafe { vst1_s16(four.as_mut_ptr(), vget_low_s16(v)) }
    } else if let Ok(two) = <&mut [i16; 2]>::try_from(&mut *to) {
        *two = [vgetq_lane_s16::<0>(v), vgetq_lane_s16::<1>(v)];
    } else {
        store_rest(to, v);
    }
}

/// [`store_some`] to a count of numbers that no block's row has. Kept out of line, as
/// [`padded`] is.
#[cold]
#[inline(never)]
#[target_feature(enable = "neon")]
fn store_rest(to: &mut [i16], v: int16x8_t) {
    let mut lanes = [0i16; 8];
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_s16(lanes.as_mut_ptr(), v) }
    to.iter_mut().zip(lanes).for_each(|(to, v)| *to = v);
}

/// Lets go the first of `rows` and takes `newest` as the last, each going through a register
/// to the place before its own.
#[inline(always)]
fn held<V: Copy, const N: usize>(rows: &mut [V; N], newest: V) {
    let mut next = newest;
    for slot in rows.iter_mut().rev() {
        next = std::mem::replace(slot, next);
    }
}

/// Sums in 32 bits and what ends them: the first four of eight and the last four, each
/// starting from the rounding and the bias.
#[derive(Clone, Copy)]
struct Wide {
    start: int32x4_t,
    /// The shift, as a count to the left.
    shift: int32x4_t,
}

impl Wide {
    #[inline]
    #[target_feature(enable = "neon")]
    fn new(last: Last) -> Self {
        Self {
            start: vdupq_n_s32(((1 << last.shift) >> 1) - (last.bias << last.shift)),
            shift: vdupq_n_s32(-(last.shift as i32)),
        }
    }

    /// The sums of `rows`, each times its tap, shifted and cut to 16 bits; the last four are
    /// the first again unless `all`.
    #[inline]
    #[target_feature(enable = "neon")]
    fn sums<const N: usize>(self, rows: &[int16x8_t; N], taps: &[i16; N], all: bool) -> int16x8_t {
        let mut low = self.start;
        for (&row, &tap) in rows.iter().zip(taps) {
            low = vmlal_n_s16(low, vget_low_s16(row), tap);
        }
        let low = vmovn_s32(vshlq_s32(low, self.shift));
        if !all {
            return vcombine_s16(low, low);
        }
        let mut high = self.start;
        for (&row, &tap) in rows.iter().zip(taps) {
            high = vmlal_high_n_s16(high, row, tap);
        }
        vcombine_s16(low, vmovn_s32(vshlq_s32(high, self.shift)))
    }
}

/// [`super::super::interp::words`].
#[target_feature(enable = "neon")]
pub(in super::super) fn words<T: Word, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps: [i16; N] = from_fn(|k| at(taps, FIRST + k));
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    let (wide, all) = (Wide::new(last), shape.w > 4);
    if shape.step == 1 {
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            let row = start.get(y * shape.stride..).unwrap_or_default();
            for (x, out) in out.chunks_mut(8).enumerate() {
                let mut some = [T::default(); 16];
                let near = window(row.get(x * 8..).unwrap_or_default(), &mut some);
                let rows: [_; N] = from_fn(|k| load_words(near.get(k..).unwrap_or_default()));
                store_some(out, wide.sums(&rows, &taps, all));
            }
        }
        return;
    }
    // Down the columns, eight of them at a time from the first row to the last: a row goes
    // into the sums of several, and is read once.
    for x in (0..shape.w).step_by(8) {
        let row = |y: usize| load_words(start.get(y * shape.stride + x..).unwrap_or_default());
        let mut rows: [_; N] = from_fn(|k| k.checked_sub(1).map_or(vdupq_n_s16(0), row));
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            held(&mut rows, row(y + N - 1));
            let out = out.get_mut(x..).unwrap_or_default();
            store_some(out, wide.sums(&rows, &taps, all));
        }
    }
}

/// Sums of bytes times halved taps in 16 bits, and what ends them. The bytes are taken as
/// signed ones, 128 less each, so that one instruction multiplies them by a tap of either
/// sign and adds; what that takes from a sum, 128 times the taps' sum, is in what the sums
/// start from. A sum on its way may pass 16 bits, which wraps and comes back: whole, it lies
/// between -7,140 and 23,460 and the rounding.
#[derive(Clone, Copy)]
struct Narrow<const N: usize> {
    taps: [int8x16_t; N],
    start: int16x8_t,
    /// The shift, as a count to the left.
    shift: int16x8_t,
    bias: int16x8_t,
}

/// Sixteen bytes as signed ones, 128 less each.
#[inline]
#[target_feature(enable = "neon")]
fn signed(bytes: uint8x16_t) -> int8x16_t {
    vreinterpretq_s8_u8(veorq_u8(bytes, vdupq_n_u8(0x80)))
}

impl<const N: usize> Narrow<N> {
    #[inline]
    #[target_feature(enable = "neon")]
    fn new<const FIRST: usize>(taps: &[i16; 8], last: Last) -> Self {
        let shift = last.shift - 1;
        let taps: [i16; N] = from_fn(|k| at(taps, FIRST + k) >> 1);
        let back = 128 * taps.iter().sum::<i16>();
        Self {
            taps: taps.map(|tap| vdupq_n_s8(tap as i8)),
            start: vdupq_n_s16(((1 << shift) >> 1) + back),
            shift: vdupq_n_s16(-(shift as i16)),
            bias: vdupq_n_s16(last.bias as i16),
        }
    }

    /// The sums of `rows`, each times its tap, shifted and less the bias: the first eight of
    /// sixteen, and the last eight if `all`.
    #[inline]
    #[target_feature(enable = "neon")]
    fn sums(self, rows: &[int8x16_t; N], all: bool) -> [int16x8_t; 2] {
        let end = |sum| vsubq_s16(vshlq_s16(sum, self.shift), self.bias);
        let mut low = self.start;
        for (&row, tap) in rows.iter().zip(self.taps) {
            low = vmlal_s8(low, vget_low_s8(row), vget_low_s8(tap));
        }
        if !all {
            return [end(low); 2];
        }
        let mut high = self.start;
        for (&row, tap) in rows.iter().zip(self.taps) {
            high = vmlal_high_s8(high, row, tap);
        }
        [end(low), end(high)]
    }
}

/// The first lanes of `sums` into `to`, sixteen at most.
#[inline]
#[target_feature(enable = "neon")]
fn store_both(to: &mut [i16], [low, high]: [int16x8_t; 2]) {
    let (first, second) = to.split_at_mut(to.len().min(8));
    store_some(first, low);
    if !second.is_empty() {
        store_some(second, high);
    }
}

/// [`super::super::interp::Source::filter`] from samples of 8 bits.
#[target_feature(enable = "neon")]
pub(in super::super) fn bytes<const FIRST: usize, const N: usize>(
    data: &[u8],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let narrow = Narrow::<N>::new::<FIRST>(taps, last);
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    let all = shape.w > 8;
    if shape.step == 1 {
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            let row = start.get(y * shape.stride..).unwrap_or_default();
            for (x, out) in out.chunks_mut(16).enumerate() {
                let mut some = [0; 32];
                let near = window(row.get(x * 16..).unwrap_or_default(), &mut some);
                let rows: [_; N] =
                    from_fn(|k| signed(load_bytes(near.get(k..).unwrap_or_default())));
                store_both(out, narrow.sums(&rows, all));
            }
        }
        return;
    }
    // Down the columns, as [`words`].
    for x in (0..shape.w).step_by(16) {
        let row = |y: usize| {
            signed(load_bytes(
                start.get(y * shape.stride + x..).unwrap_or_default(),
            ))
        };
        let mut rows: [_; N] = from_fn(|k| k.checked_sub(1).map_or(vdupq_n_s8(0), row));
        for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
            held(&mut rows, row(y + N - 1));
            let out = out.get_mut(x..).unwrap_or_default();
            store_both(out, narrow.sums(&rows, all));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::arch::aarch64::{vgetq_lane_s16, vgetq_lane_u8};

    use super::*;

    /// The loads and the store are the only `unsafe` here, and Miri runs these where it has
    /// no shifts by a register to run the filters with.
    #[test]
    fn loads_and_stores_stay_within_what_they_are_given() {
        assert!(crate::simd::aarch64::has_neon());
        let words: [u16; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let bytes: [u8; 17] = std::array::from_fn(|i| i as u8 + 1);
        for len in 0..=words.len() {
            // SAFETY: the processor has NEON, as was just checked.
            let (first, last) = unsafe {
                let v = load_words(&words[..len]);
                (vgetq_lane_s16::<0>(v), vgetq_lane_s16::<7>(v))
            };
            assert_eq!(first, i16::from(len > 0));
            assert_eq!(last, if len >= 8 { 8 } else { 0 });
            let mut out = [-1i16; 9];
            // SAFETY: as above.
            unsafe { store_some(&mut out[..len], vdupq_n_s16(7)) };
            let stored = len.min(8);
            assert!(out[..stored].iter().all(|&v| v == 7));
            assert!(out[stored..].iter().all(|&v| v == -1));
        }
        for len in 0..=bytes.len() {
            // SAFETY: as above.
            let (first, last) = unsafe {
                let v = load_bytes(&bytes[..len]);
                (vgetq_lane_u8::<0>(v), vgetq_lane_u8::<15>(v))
            };
            assert_eq!(first, u8::from(len > 0));
            assert_eq!(last, if len >= 16 { 16 } else { 0 });
            let mut some = [9u8; 16];
            let near = window(&bytes[..len], &mut some);
            assert_eq!(near[..len.min(16)], bytes[..len.min(16)]);
            assert!(near[len.min(16)..].iter().all(|&v| v == 0));
        }
    }
}
