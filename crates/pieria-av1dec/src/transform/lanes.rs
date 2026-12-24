//! The steps of the inverse transforms on rows or columns side by side, written so that the
//! compiler makes vector instructions of them: four values of 32 bits, or eight of 16.
//!
//! Neither may give another result than the specification's steps, whatever the
//! coefficients. In [`Wide`] no sum leaves 32 bits: a value is at most 18 bits (the
//! coefficients are held to `BitDepth + 8`, `H` holds what it stores), `B` adds two products
//! of that and 13 bits with sines and cosines whose squares sum to one, and the ADST4 adds
//! products whose factors sum to less than 10,951. [`Narrow`] is only used for blocks whose
//! coefficients are too small for any value to reach 16 bits (`transform::is_narrow`).

use super::steps::{Held, Lanes};
use crate::plane::Sample;

/// `SINPI_1_9` to `SINPI_4_9`.
pub(crate) const SINPI: [i32; 4] = [1321, 2482, 3344, 3803];

/// `Round2( x, 12 )`.
#[inline(always)]
fn round12(x: i32) -> i32 {
    x.wrapping_add(1 << 11) >> 12
}

/// The inverse ADST4 process for one row or column.
#[inline(always)]
fn adst4([t0, t1, t2, t3]: [i32; 4]) -> [i32; 4] {
    let [s1, s2, s3, s4] = SINPI;
    let x0 = s1 * t0 + s4 * t2 + s2 * t3;
    let x1 = s2 * t0 - s1 * t2 - s4 * t3;
    let x2 = s3 * (t0 - t2 + t3);
    let x3 = s3 * t1;
    [
        round12(x0 + x3),
        round12(x1 + x3),
        round12(x2),
        round12(x0 + x1 - x3),
    ]
}

/// `f` of each lane of `a` and `b`, which gives a value for each of two results.
#[inline(always)]
fn both<T: Copy + Default, const N: usize>(
    a: [T; N],
    b: [T; N],
    f: impl Fn(T, T) -> (T, T),
) -> ([T; N], [T; N]) {
    let (mut x, mut y) = ([T::default(); N], [T::default(); N]);
    for ((x, y), (&a, &b)) in x.iter_mut().zip(&mut y).zip(a.iter().zip(&b)) {
        (*x, *y) = f(a, b);
    }
    (x, y)
}

/// The rows of `mids` a block of `N` rows writes, those past the end left out.
#[inline(always)]
fn put_rows<T: Copy + Default, const N: usize>(
    t: &[[T; N]],
    reversed: bool,
    mids: &mut [i16],
    stride: usize,
    value: impl Fn(T) -> i16,
) {
    for (l, row) in mids.chunks_mut(stride).take(N).enumerate() {
        let values = t
            .iter()
            .map(|t| value(t.get(l).copied().unwrap_or_default()));
        if reversed {
            row.iter_mut().rev().zip(values).for_each(|(o, v)| *o = v);
        } else {
            row.iter_mut().zip(values).for_each(|(o, v)| *o = v);
        }
    }
}

/// The rows of `block` turned into its columns.
#[inline(always)]
fn transpose(block: &[[i16; 8]; 8]) -> [[i16; 8]; 8] {
    let mut out = [[0; 8]; 8];
    for (i, row) in block.iter().enumerate() {
        for (out, &v) in out.iter_mut().zip(row) {
            out.iter_mut().skip(i).take(1).for_each(|o| *o = v);
        }
    }
    out
}

/// Four rows or columns, each value in 32 bits.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Wide([i32; 4]);

impl Lanes for Wide {
    type Has = ();
    const COUNT: usize = 4;

    #[inline(always)]
    fn from_coefs((): (), from: &[i32]) -> Self {
        let mut to = Self::default();
        to.0.iter_mut().zip(from).for_each(|(t, &v)| *t = v);
        to
    }

    #[inline(always)]
    fn from_mids((): (), from: &[i16]) -> Self {
        let mut to = Self::default();
        to.0.iter_mut()
            .zip(from)
            .for_each(|(t, &v)| *t = i32::from(v));
        to
    }

    #[inline(always)]
    fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self) {
        let (x, y) = both(self.0, other.0, |a, b| {
            (round12(a * cos - b * sin), round12(a * sin + b * cos))
        });
        (Self(x), Self(y))
    }

    #[inline(always)]
    fn scaled(self, by: i32) -> Self {
        Self(self.0.map(|v| round12(v * by)))
    }

    #[inline(always)]
    fn sum_difference(self, other: Self, held: Held) -> (Self, Self) {
        let hold = |v: i32| v.max(held.low).min(held.high);
        let (x, y) = both(self.0, other.0, |a, b| (hold(a + b), hold(a - b)));
        (Self(x), Self(y))
    }

    #[inline(always)]
    fn negated(self) -> Self {
        Self(self.0.map(|v| -v))
    }

    #[inline(always)]
    fn shifted(self, by: u32) -> Self {
        Self(self.0.map(|v| v << by))
    }

    #[inline(always)]
    fn adst4(t: [Self; 4]) -> [Self; 4] {
        let mut out = [Self::default(); 4];
        for l in 0..Self::COUNT {
            let values = adst4(t.map(|t| t.0.get(l).copied().unwrap_or(0)));
            for (o, v) in out.iter_mut().zip(values) {
                o.0.get_mut(l).into_iter().for_each(|o| *o = v);
            }
        }
        out
    }

    #[inline(always)]
    fn put_mids(t: &[Self], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
        let half = (1 << shift) >> 1;
        let (low, high) = (i32::from(i16::MIN), i32::from(i16::MAX));
        let mut out = [[0i32; 4]; 64];
        for (o, t) in out.iter_mut().zip(t) {
            *o = t.0.map(|v| ((v + half) >> shift).max(low).min(high));
        }
        let out = out.get(..t.len()).unwrap_or_default();
        put_rows(out, reversed, mids, stride, |v| v as i16);
    }

    #[inline(always)]
    fn add_to<T: Sample>(self, samples: &mut [T], max: u16) {
        let add = |s: &mut T, v: i32| {
            let sum = Into::<i32>::into(*s) + ((v + 8) >> 4);
            *s = T::new(sum.max(0).min(max.into()));
        };
        if let Some(samples) = samples.first_chunk_mut::<4>() {
            samples.iter_mut().zip(self.0).for_each(|(s, v)| add(s, v));
        } else {
            samples.iter_mut().zip(self.0).for_each(|(s, v)| add(s, v));
        }
    }
}

/// Eight rows or columns, each value in 16 bits, which every value of the block fits in.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Narrow([i16; 8]);

impl Lanes for Narrow {
    type Has = ();
    const COUNT: usize = 8;

    #[inline(always)]
    fn from_coefs((): (), from: &[i32]) -> Self {
        let mut to = Self::default();
        to.0.iter_mut().zip(from).for_each(|(t, &v)| *t = v as i16);
        to
    }

    #[inline(always)]
    fn from_mids((): (), from: &[i16]) -> Self {
        let mut to = Self::default();
        to.0.iter_mut().zip(from).for_each(|(t, &v)| *t = v);
        to
    }

    #[inline(always)]
    fn rotated(self, other: Self, cos: i32, sin: i32) -> (Self, Self) {
        // The factors fit in 16 bits, so the products are of 16 bits by 16.
        let (cos, sin) = (cos as i16, sin as i16);
        let times = |v: i16, by: i16| i32::from(v) * i32::from(by);
        let (x, y) = both(self.0, other.0, |a, b| {
            (
                round12(times(a, cos) - times(b, sin)) as i16,
                round12(times(a, sin) + times(b, cos)) as i16,
            )
        });
        (Self(x), Self(y))
    }

    #[inline(always)]
    fn scaled(self, by: i32) -> Self {
        let by = by as i16;
        Self(self.0.map(|v| round12(i32::from(v) * i32::from(by)) as i16))
    }

    #[inline(always)]
    fn sum_difference(self, other: Self, _: Held) -> (Self, Self) {
        let (x, y) = both(self.0, other.0, |a, b| {
            (a.saturating_add(b), a.saturating_sub(b))
        });
        (Self(x), Self(y))
    }

    #[inline(always)]
    fn negated(self) -> Self {
        Self(self.0.map(|v| v.wrapping_neg()))
    }

    #[inline(always)]
    fn shifted(self, by: u32) -> Self {
        Self(self.0.map(|v| v << by))
    }

    #[inline(always)]
    fn adst4(t: [Self; 4]) -> [Self; 4] {
        let mut out = [Self::default(); 4];
        for l in 0..Self::COUNT {
            let values = adst4(t.map(|t| i32::from(t.0.get(l).copied().unwrap_or(0))));
            for (o, v) in out.iter_mut().zip(values) {
                o.0.get_mut(l).into_iter().for_each(|o| *o = v as i16);
            }
        }
        out
    }

    #[inline(always)]
    fn put_mids(t: &[Self], reversed: bool, shift: u32, mids: &mut [i16], stride: usize) {
        let half = (1 << shift) >> 1;
        let w = t.len();
        // The values of eight places of the rows, turned into eight rows.
        for to in (0..w).step_by(8) {
            let mut block = [[0i16; 8]; 8];
            for (k, block) in block.iter_mut().enumerate().take(w - to) {
                let from = if reversed { w - 1 - to - k } else { to + k };
                let t = t.get(from).copied().unwrap_or_default();
                *block = t.0.map(|v| v.wrapping_add(half) >> shift);
            }
            let rows = mids.chunks_mut(stride).zip(transpose(&block));
            for (row, values) in rows {
                let row = row.get_mut(to..).unwrap_or_default();
                if let Some(row) = row.first_chunk_mut() {
                    *row = values;
                } else {
                    row.iter_mut().zip(values).for_each(|(o, v)| *o = v);
                }
            }
        }
    }

    #[inline(always)]
    fn add_to<T: Sample>(self, samples: &mut [T], max: u16) {
        // A sample of up to 10 bits and a residual of 12: 16 bits hold the sum.
        let add = |s: &mut T, v: i16| {
            let sample: u16 = (*s).into();
            let sum = (sample as i16).wrapping_add(v.wrapping_add(8) >> 4);
            *s = T::narrow(sum.max(0).min(max as i16));
        };
        if let Some(samples) = samples.first_chunk_mut::<8>() {
            samples.iter_mut().zip(self.0).for_each(|(s, v)| add(s, v));
        } else {
            samples.iter_mut().zip(self.0).for_each(|(s, v)| add(s, v));
        }
    }
}
