//! Sample planes and block grids: the storage a picture's samples and per-block values live
//! in. Reads outside one give a default and writes outside one do nothing, so damaged data
//! can't reach past them.
//!
//! A plane holds bytes at 8 bits and 16-bit numbers above ([`Samples`]); what works on samples
//! is written once for both ([`Sample`]) and picks the one it has a block or a line at a time.
//! The planes of a picture being decoded hold only the lines still worked on, from
//! [`Plane::base`] down: lines finished with are let go, and their room used again.

use pieria_core::{Error, Limits};

use crate::inter::interp::Source;
use crate::simd;

/// A sample as a plane holds it.
pub(crate) trait Sample: Copy + Default + PartialOrd + 'static {
    /// `samples` as the kind they are, and the same to write.
    #[cfg(target_arch = "x86_64")]
    fn part(samples: &[Self]) -> Part<'_>;
    #[cfg(target_arch = "x86_64")]
    fn part_mut(samples: &mut [Self]) -> PartMut<'_>;

    /// The sample `v`, which is in its range.
    fn new(v: i32) -> Self;

    /// Its value.
    fn int(self) -> i32;

    /// The sample `v`, which is in its range.
    fn from_short(v: i16) -> Self;

    /// Its value in 16 bits, which hold a sample and small sums of them: a vector takes twice
    /// as many as of 32.
    fn short(self) -> i16;

    /// What holds a sum of samples times an interpolation filter's taps, whose sizes sum to
    /// 112 at most.
    type Sum: Copy + Default;

    /// Adds `tap` times each of `samples` to its sum.
    fn gather(sums: &mut [Self::Sum], samples: &[Self], tap: i16);

    /// A whole sum shifted down by `shift`, the bit depth less 8, which fits 16 bits.
    fn settle(sum: Self::Sum, shift: u32) -> i16;

    /// `near` filtered with `taps`, and shifted down by `shift`.
    #[inline(always)]
    fn filter<const N: usize>(near: &[Self; N], taps: &[i16; N], shift: u32) -> i16 {
        let mut sum = [Self::Sum::default()];
        for (s, &tap) in near.iter().zip(taps) {
            Self::gather(&mut sum, std::slice::from_ref(s), tap);
        }
        let [sum] = sum;
        Self::settle(sum, shift)
    }

    /// Filters the `wh` samples from `src` across with `taps` into `out`, the sums shifted down
    /// by `shift`: with vector instructions where they were found to help.
    fn across<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        shift: u32,
        out: &mut [i16],
    );

    /// Filters down, likewise.
    fn down<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        shift: u32,
        out: &mut [i16],
    );
}

impl Sample for u8 {
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn part(samples: &[Self]) -> Part<'_> {
        Part::Bytes(samples)
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn part_mut(samples: &mut [Self]) -> PartMut<'_> {
        PartMut::Bytes(samples)
    }

    #[inline(always)]
    fn new(v: i32) -> Self {
        v as Self
    }

    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(self)
    }

    #[inline(always)]
    fn from_short(v: i16) -> Self {
        v as Self
    }

    #[inline(always)]
    fn short(self) -> i16 {
        self as i16
    }

    /// 16 bits hold every sum: 88 * 255 at most, and no more than that below 0. Sums on the
    /// way there may pass them and come back.
    type Sum = i16;

    #[inline(always)]
    fn gather(sums: &mut [i16], samples: &[Self], tap: i16) {
        for (sum, &s) in sums.iter_mut().zip(samples) {
            *sum = sum.wrapping_add(i16::from(s).wrapping_mul(tap));
        }
    }

    /// Bytes are samples of 8 bits, whose sums aren't shifted.
    #[inline(always)]
    fn settle(sum: i16, shift: u32) -> i16 {
        debug_assert_eq!(shift, 0);
        sum
    }

    #[inline(always)]
    fn across<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        _: u32,
        out: &mut [i16],
    ) {
        simd::across_bytes(src, wh, taps, out);
    }

    #[inline(always)]
    fn down<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        _: u32,
        out: &mut [i16],
    ) {
        simd::down_bytes(src, wh, taps, out);
    }
}

impl Sample for u16 {
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn part(samples: &[Self]) -> Part<'_> {
        Part::Words(samples)
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn part_mut(samples: &mut [Self]) -> PartMut<'_> {
        PartMut::Words(samples)
    }

    #[inline(always)]
    fn new(v: i32) -> Self {
        v as Self
    }

    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(self)
    }

    #[inline(always)]
    fn from_short(v: i16) -> Self {
        v as Self
    }

    #[inline(always)]
    fn short(self) -> i16 {
        self as i16
    }

    type Sum = i32;

    #[inline(always)]
    fn gather(sums: &mut [i32], samples: &[Self], tap: i16) {
        for (sum, &s) in sums.iter_mut().zip(samples) {
            *sum += i32::from(s) * i32::from(tap);
        }
    }

    #[inline(always)]
    fn settle(sum: i32, shift: u32) -> i16 {
        (sum >> shift) as i16
    }

    #[inline(always)]
    fn across<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        shift: u32,
        out: &mut [i16],
    ) {
        simd::across_words(src, wh, taps, shift, out);
    }

    #[inline(always)]
    fn down<const N: usize>(
        src: Source<'_, Self>,
        wh: [usize; 2],
        taps: &[i16; N],
        shift: u32,
        out: &mut [i16],
    ) {
        simd::down_words(src, wh, taps, shift, out);
    }
}

/// Samples a line after another: bytes at 8 bits, 16-bit numbers above.
#[derive(Debug, Clone)]
pub(crate) enum Samples {
    Bytes(Vec<u8>),
    Words(Vec<u16>),
}

impl Default for Samples {
    fn default() -> Self {
        Self::Bytes(Vec::new())
    }
}

/// Samples of a plane others read, as [`Samples`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum Part<'a> {
    Bytes(&'a [u8]),
    Words(&'a [u16]),
}

/// The same to write.
#[cfg(target_arch = "x86_64")]
#[derive(Debug)]
pub(crate) enum PartMut<'a> {
    Bytes(&'a mut [u8]),
    Words(&'a mut [u16]),
}

/// Runs `$body` with `$d` the samples of `$samples`, whichever kind they are; those of a
/// [`Part`] after `part`.
macro_rules! of_either {
    (part $samples:expr, $d:ident => $body:expr) => {
        match $samples {
            $crate::plane::Part::Bytes($d) => $body,
            $crate::plane::Part::Words($d) => $body,
        }
    };
    ($samples:expr, $d:ident => $body:expr) => {
        match $samples {
            $crate::plane::Samples::Bytes($d) => $body,
            $crate::plane::Samples::Words($d) => $body,
        }
    };
}
pub(crate) use of_either;

impl Samples {
    /// No samples, of the kind `bit_depth` takes.
    fn none(bit_depth: u32) -> Self {
        if bit_depth > 8 {
            Self::Words(Vec::new())
        } else {
            Self::Bytes(Vec::new())
        }
    }

    /// Whether they are the kind `bit_depth` takes.
    pub(crate) fn suits(&self, bit_depth: u32) -> bool {
        matches!(self, Self::Words(_)) == (bit_depth > 8)
    }

    /// Makes them `len` samples of the kind `bit_depth` takes, whatever is in them.
    pub(crate) fn make(&mut self, len: usize, bit_depth: u32) {
        if !self.suits(bit_depth) {
            *self = Self::none(bit_depth);
        }
        self.resize(len, 0);
    }

    /// The 16-bit samples, none if they are bytes.
    pub(crate) fn into_words(self) -> Vec<u16> {
        match self {
            Self::Words(d) => d,
            Self::Bytes(_) => Vec::new(),
        }
    }

    /// The samples as one to read.
    pub(crate) fn part(&self) -> Part<'_> {
        match self {
            Self::Bytes(d) => Part::Bytes(d),
            Self::Words(d) => Part::Words(d),
        }
    }

    /// How many there are.
    pub(crate) fn len(&self) -> usize {
        of_either!(self, d => d.len())
    }

    /// Makes them `len`, any more of `value`.
    fn resize(&mut self, len: usize, value: u16) {
        of_either!(self, d => d.resize(len, Sample::new(i32::from(value))));
    }

    /// The sample at `i`, 0 past the last.
    #[cfg(test)]
    pub(crate) fn get(&self, i: usize) -> u16 {
        of_either!(self, d => d.get(i).map_or(0, |v| v.int() as u16))
    }

    /// Sets the samples from `at` on to those of `from` from `start` on, `n` of them, if both
    /// hold them and are of one kind.
    pub(crate) fn copy(&mut self, at: usize, from: Part<'_>, start: usize, n: usize) {
        fn copy<S: Copy>(to: &mut [S], at: usize, from: &[S], start: usize, n: usize) {
            if let (Some(to), Some(from)) = (to.get_mut(at..at + n), from.get(start..start + n)) {
                to.copy_from_slice(from);
            }
        }
        match (self, from) {
            (Self::Bytes(to), Part::Bytes(from)) => copy(to, at, from, start, n),
            (Self::Words(to), Part::Words(from)) => copy(to, at, from, start, n),
            _ => {}
        }
    }
}

/// `w` samples of each line of `data`, lines `stride` apart, the first starting at `at`.
#[inline(always)]
pub(crate) fn lines<S>(
    data: &[S],
    at: usize,
    stride: usize,
    w: usize,
) -> impl Iterator<Item = &[S]> {
    data.get(at..)
        .unwrap_or_default()
        .chunks(stride.max(1))
        .map(move |l| l.get(..w).unwrap_or_default())
}

/// As [`lines`], to write.
#[inline(always)]
pub(crate) fn lines_mut<S>(
    data: &mut [S],
    at: usize,
    stride: usize,
    w: usize,
) -> impl Iterator<Item = &mut [S]> {
    data.get_mut(at..)
        .unwrap_or_default()
        .chunks_mut(stride.max(1))
        .map(move |l| l.get_mut(..w).unwrap_or_default())
}

/// One colour plane, a line after another with no padding.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane {
    pub(crate) samples: Samples,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The first line held; the lines above it were let go.
    base: usize,
    /// The line after the last held.
    held: usize,
    /// The lines above this one are no longer needed.
    done: usize,
}

impl Plane {
    /// A plane of `width` by `height` samples of `value` as 16-bit numbers, within `limits`.
    #[cfg(test)]
    pub(crate) fn new(
        width: usize,
        height: usize,
        value: u16,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let mut plane = Self::default();
        plane.reset(width, height, 16, limits)?;
        plane.cover(height, Some(value));
        Ok(plane)
    }

    /// Makes this a plane of `width` by `height` samples at `bit_depth`, holding no line yet;
    /// its room is kept if it suits. The whole plane is within `limits`.
    pub(crate) fn reset(
        &mut self,
        width: usize,
        height: usize,
        bit_depth: u32,
        limits: &Limits,
    ) -> Result<(), Error> {
        let count = (width as u64).saturating_mul(height as u64);
        let each = if bit_depth > 8 { 2 } else { 1 };
        limits.allocation(count.saturating_mul(each), 0)?;
        if self.width != width || !self.samples.suits(bit_depth) {
            self.samples = Samples::none(bit_depth);
        }
        (self.width, self.height) = (width, height);
        (self.base, self.held, self.done) = (0, 0, 0);
        Ok(())
    }

    /// Makes the plane hold its lines from those not let go to line `end`, or its last. Lines
    /// it didn't hold before are filled with `value` if given, else hold anything.
    pub(crate) fn cover(&mut self, end: usize, value: Option<u16>) {
        let end = end.min(self.height);
        let before = self.held;
        if end <= before {
            return;
        }
        let w = self.width;
        if (end - self.base) * w > self.samples.len() && self.done > self.base {
            // Move what is still needed up over the lines let go.
            let from = self.done.min(before);
            let (at, stop) = ((from - self.base) * w, (before - self.base) * w);
            of_either!(&mut self.samples, d => d.copy_within(at..stop, 0));
            self.base = from;
        }
        let len = (end - self.base) * w;
        if self.samples.len() < len {
            self.samples.resize(len, 0);
        }
        if let Some(v) = value {
            let new = (before - self.base) * w..len;
            of_either!(&mut self.samples, d => {
                let new = d.get_mut(new).unwrap_or_default();
                new.fill(Sample::new(i32::from(v)));
            });
        }
        self.held = end;
    }

    /// Says the lines above `line` are no longer needed.
    pub(crate) fn let_go(&mut self, line: usize) {
        self.done = self.done.max(line);
    }

    /// Where sample (`x`, `y`) lies in the samples held; past their end if it isn't there.
    #[inline(always)]
    pub(crate) fn at(&self, x: usize, y: usize) -> usize {
        match y.checked_sub(self.base) {
            Some(line) if x < self.width => line * self.width + x,
            _ => usize::MAX,
        }
    }

    /// The sample at (`x`, `y`), 0 outside the plane.
    #[cfg(test)]
    pub(crate) fn get(&self, x: usize, y: usize) -> u16 {
        self.samples.get(self.at(x, y))
    }

    /// Sets the sample at (`x`, `y`), if the plane holds it.
    #[cfg(test)]
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        let at = self.at(x, y);
        of_either!(&mut self.samples, d => {
            if let Some(s) = d.get_mut(at) {
                *s = Sample::new(i32::from(value));
            }
        });
    }
}
