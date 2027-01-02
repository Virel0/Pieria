//! Vector instructions for pictures of 8 bits (`docs/decisions/simd.md`), each beside its twin in
//! [`crate::plain`]: the twin is what every other processor runs, and what the tests and the
//! `deinterlace` fuzz target compare these with, byte for byte.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, and loads and stores of whole arrays. The
//! functions take slices and integers, never pointers.
//!
//! Sixteen samples are made at once: their movement, their edges and their estimates in bytes, and
//! their sums in 16 bits, which hold them as no class's weights above zero add up to more than 128.

use crate::plain::{self, Near, Sample, Tally};
use crate::standing::Held;
use crate::weights::Weights;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as vector;
#[cfg(target_arch = "x86_64")]
mod x86;
#[cfg(target_arch = "x86_64")]
use x86 as vector;

/// Instructions the processor was found to have: the proof the functions of the architecture
/// files need before they run. Its field is private to this module and only [`level`] and
/// [`sets`] make one, each after checking the processor at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level(Kind);

/// The instruction sets the module has code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The twins, which every processor runs.
    Scalar,
    /// aarch64's NEON or x86-64's SSE4.1.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    Vector,
}

/// The best instructions the processor has. The standard library looks once and remembers.
pub(crate) fn level() -> Level {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return Level(Kind::Vector);
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        return Level(Kind::Vector);
    }
    Level(Kind::Scalar)
}

/// Every level the processor can run, the twins first: for the tests and the fuzz target,
/// which compare each with the twins.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn sets() -> Vec<Level> {
    let mut out = vec![Level(Kind::Scalar)];
    if level() != Level(Kind::Scalar) {
        out.push(level());
    }
    out
}

/// Where a line's whole blocks start, and how many there are, of the `inner` samples of it that have all
/// they need on both sides: as many as fit, and one more that ends at the last, over part of the one
/// before it, so that no sample in between is made one at a time. None where not even one fits.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn spans(inner: usize) -> [(usize, usize); 2] {
    [
        (0, inner / 16),
        (
            inner.saturating_sub(16),
            usize::from(inner > 16 && !inner.is_multiple_of(16)),
        ),
    ]
}

/// `count` blocks of sixteen samples of `row`, the first from the one at `from` on. Taken so, before a
/// loop over as many, none of them is checked for in it.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline(always)]
fn blocks(row: &[u8], from: usize, count: usize) -> Option<&[[u8; 16]]> {
    row.get(from..)?.as_chunks::<16>().0.get(..count)
}

/// [`blocks`], to be written.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline(always)]
fn blocks_mut(row: &mut [u8], from: usize, count: usize) -> Option<&mut [[u8; 16]]> {
    row.get_mut(from..)?
        .as_chunks_mut::<16>()
        .0
        .get_mut(..count)
}

/// A sample with its lines' work for each level: the twins' at every one, but for bytes.
pub(crate) trait Lines: Sample {
    /// Those of `held` that hold such samples.
    fn held(held: &mut Held) -> &mut [Vec<Self>; 2];

    /// [`plain::differ`] of a whole line.
    fn differ(at: Level, a: &[Self], b: &[Self], out: &mut [u8]) {
        let _ = at;
        plain::differ(0, a, b, out);
    }

    /// [`plain::stand`] of a whole line.
    fn stand(
        at: Level,
        apart: [&[u8]; 3],
        woven: [&[Self]; 2],
        around: [&[Self]; 2],
        counts: &mut [u8],
    ) {
        let _ = at;
        plain::stand(0, apart, woven, around, counts);
    }

    /// [`plain::hold`] of a whole line.
    fn hold(
        at: Level,
        counts: [&[u8]; 3],
        woven: [&[Self]; 2],
        moved: &mut [u8],
        lines: [&mut [Self]; 2],
    ) {
        let _ = at;
        plain::hold(0, counts, woven, moved, lines);
    }

    /// [`plain::line`] of a whole line, `room` being room for one.
    fn line(
        at: Level,
        near: &Near<'_, Self>,
        by: (&[u8], &Weights),
        step: usize,
        (room, out): (&mut [u8], &mut [Self]),
    ) {
        let _ = (at, room);
        plain::line(near, by, step, out);
    }

    /// [`plain::tally`] of a whole line.
    fn tally(at: Level, own: [&[Self]; 3], others: [&[Self]; 2], tallies: &mut [Tally]) {
        let _ = at;
        plain::tally(0, own, others, tallies);
    }
}

impl Lines for [u8; 2] {
    fn held(held: &mut Held) -> &mut [Vec<Self>; 2] {
        &mut held.ten
    }
}

impl Lines for u8 {
    fn held(held: &mut Held) -> &mut [Vec<Self>; 2] {
        &mut held.eight
    }

    fn differ(at: Level, a: &[u8], b: &[u8], out: &mut [u8]) {
        match at.0 {
            Kind::Scalar => plain::differ(0, a, b, out),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Kind::Vector => vector::differ(a, b, out),
        }
    }

    fn stand(
        at: Level,
        apart: [&[u8]; 3],
        woven: [&[u8]; 2],
        around: [&[u8]; 2],
        counts: &mut [u8],
    ) {
        match at.0 {
            Kind::Scalar => plain::stand(0, apart, woven, around, counts),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Kind::Vector => vector::stand(apart, woven, around, counts),
        }
    }

    fn hold(
        at: Level,
        counts: [&[u8]; 3],
        woven: [&[u8]; 2],
        moved: &mut [u8],
        lines: [&mut [u8]; 2],
    ) {
        match at.0 {
            Kind::Scalar => plain::hold(0, counts, woven, moved, lines),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Kind::Vector => vector::hold(counts, woven, moved, lines),
        }
    }

    fn line(
        at: Level,
        near: &Near<'_, u8>,
        by: (&[u8], &Weights),
        step: usize,
        (room, out): (&mut [u8], &mut [u8]),
    ) {
        match at.0 {
            Kind::Scalar => plain::line(near, by, step, out),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Kind::Vector => vector::line(near, by, step, (room, out)),
        }
    }

    fn tally(at: Level, own: [&[u8]; 3], others: [&[u8]; 2], tallies: &mut [Tally]) {
        match at.0 {
            Kind::Scalar => plain::tally(0, own, others, tallies),
            #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
            Kind::Vector => vector::tally(own, others, tallies),
        }
    }
}

/// [`plain::steps`] and [`plain::smooth`] of a whole line, `raw` being room for one.
pub(crate) fn moved(at: Level, apart: [&[u8]; 5], step: usize, raw: &mut [u8], out: &mut [u8]) {
    match at.0 {
        Kind::Scalar => {
            plain::steps(0, apart, raw);
            plain::smooth(0..out.len(), raw, step, out);
        }
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::moved(apart, step, raw, out),
    }
}

/// [`plain::spread`] of a whole line.
pub(crate) fn spread(at: Level, line: &[u8], out: &mut [u8]) {
    match at.0 {
        Kind::Scalar => plain::spread(0..out.len(), line, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::spread(line, out),
    }
}
