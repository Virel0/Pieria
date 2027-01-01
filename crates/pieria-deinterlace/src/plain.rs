//! The arithmetic in plain Rust: what every processor can run, and what the vector code in
//! [`crate::simd`] is held to.

use std::ops::Range;

use crate::weights::{Weights, class};

/// A sample as a picture's planes hold it.
pub(crate) trait Sample: Copy + Default + Send + Sync {
    /// The bits below those of 8: movement is counted in steps of 8 bits.
    const FINER: u32;
    /// The largest value.
    const MOST: i32;
    /// Its value.
    fn int(self) -> i32;
    /// `value` brought into the samples' range.
    fn of(value: i32) -> Self;
}

impl Sample for u8 {
    const FINER: u32 = 0;
    const MOST: i32 = 255;
    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(self)
    }
    #[inline(always)]
    fn of(value: i32) -> Self {
        value.clamp(0, Self::MOST) as u8
    }
}

/// A sample of 10 bits as P010 has it: in the high bits of two bytes, the low one first.
impl Sample for [u8; 2] {
    const FINER: u32 = 2;
    const MOST: i32 = 1023;
    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(u16::from_le_bytes(self) >> 6)
    }
    #[inline(always)]
    fn of(value: i32) -> Self {
        ((value.clamp(0, Self::MOST) as u16) << 6).to_le_bytes()
    }
}

/// The lines a missing one is made of, all as long as it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Near<'a, S> {
    /// The field's own: three lines above, one above, one below, three below.
    pub(crate) own: [&'a [S]; 4],
    /// The field before's: two lines above, the line itself, two below.
    pub(crate) before: [&'a [S]; 3],
    /// The field after's.
    pub(crate) after: [&'a [S]; 3],
}

/// The mean of two, halves up, as vector instructions have it.
#[inline(always)]
fn mean(a: i32, b: i32) -> i32 {
    (a + b + 1) >> 1
}

/// The place `x` in a line of `wide` samples, `step`, one or two, from one of a channel to its next: the
/// last of its channel where that is outside.
#[inline(always)]
fn inside(x: isize, wide: usize, step: usize) -> usize {
    let (wide, step) = (wide as isize, step as isize);
    let channel = x & (step - 1);
    x.clamp(channel, (wide - step + channel).max(channel)) as usize
}

/// How far apart two lines are from sample `from` on, in steps of 8 bits.
pub(crate) fn differ<S: Sample>(from: usize, a: &[S], b: &[S], out: &mut [u8]) {
    for ((out, a), b) in out.iter_mut().zip(a).zip(b).skip(from) {
        *out = (a.int().abs_diff(b.int()) >> S::FINER).min(255) as u8;
    }
}

/// How much the picture moves at each sample of a line from sample `from` on, each by itself, from how
/// far apart two pictures are two lines above it, one above, there, one below and two below: there
/// counts as much as the four around it.
pub(crate) fn steps(from: usize, apart: [&[u8]; 5], raw: &mut [u8]) {
    let [a, b, c, d, e] = apart.map(|line| line.iter().skip(from));
    let lines = a.zip(b).zip(c).zip(d).zip(e);
    for (raw, ((((a, b), c), d), e)) in raw.iter_mut().skip(from).zip(lines) {
        let [a, b, c, d, e] = [a, b, c, d, e].map(|&v| i32::from(v));
        *raw = mean(c, mean(mean(b, d), mean(a, e))) as u8;
    }
}

/// The same with the samples on both sides of each of `range`, `step` away.
pub(crate) fn smooth(range: Range<usize>, raw: &[u8], step: usize, out: &mut [u8]) {
    let at = |x: isize| {
        let at = inside(x, raw.len(), step);
        i32::from(raw.get(at).copied().unwrap_or_default())
    };
    let skipped = range.start;
    for (x, out) in range.clone().zip(out.iter_mut().skip(skipped)) {
        let (x, step) = (x as isize, step as isize);
        *out = mean(mean(at(x - step), at(x + step)), at(x)) as u8;
    }
}

/// How much worse a slanted edge has to look than it may to be taken, in steps of 8 bits.
pub(crate) const SLANTED: i32 = 3;

/// Makes the samples `range` of the missing line `near` lies around, moving by `moved`.
pub(crate) fn line<S: Sample>(
    range: Range<usize>,
    near: &Near<'_, S>,
    (moved, weights): (&[u8], &Weights),
    step: usize,
    out: &mut [S],
) {
    let wide = out.len();
    let of = |line: &[S], x: isize| {
        let value = line.get(inside(x, wide, step));
        value.copied().unwrap_or_default().int()
    };
    let by = |weights: &[i8; 16], class: usize| weights.get(class).copied().map_or(0, i32::from);
    let [far_up, up, down, far_down] = near.own;
    let skipped = range.start;
    for (at, out) in range.clone().zip(out.iter_mut().skip(skipped)) {
        let (x, step) = (at as isize, step as isize);
        let class = class(moved.get(at).copied().unwrap_or_default());
        let (above, below) = (of(up, x), of(down, x));
        // The edge: straight, or up to the right, or up to the left.
        let apart = |x: isize, to: isize| (of(up, x + to) - of(down, x - to)).abs();
        let cost = |to: isize| {
            let around = mean(apart(x - step, to), apart(x + step, to));
            mean(around, apart(x, to))
        };
        let slanted = SLANTED << S::FINER;
        let (mut edge, mut least) = (mean(above, below), cost(0));
        for to in [step, -step] {
            let cost = cost(to) + slanted;
            if cost < least {
                (edge, least) = (mean(of(up, x + to), of(down, x - to)), cost);
            }
        }
        let [
            [before_up, before, before_down],
            [after_up, after, after_down],
        ] = [near.before, near.after].map(|lines| lines.map(|line| of(line, x)));
        let median = mean(before, after).clamp(above.min(below), above.max(below));
        let around = mean(mean(before_up, before_down), mean(after_up, after_down));
        let sum = (above + below) * by(&weights.kept, class)
            + (before + after) * by(&weights.woven, class)
            + edge * by(&weights.edge, class)
            + median * by(&weights.median, class)
            + mean(of(far_up, x), of(far_down, x)) * by(&weights.far, class)
            - around * by(&weights.around, class);
        *out = S::of((sum + 32) >> 6);
    }
}

/// What a part of a picture says of its fields, added up over its samples in steps of 8 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Tally {
    /// How far the field after stands out of the lines above and below.
    pub(crate) after: u32,
    /// How far the field before does.
    pub(crate) before: u32,
    /// How far the field's own lines do, of their neighbours in it.
    pub(crate) own: u32,
    /// How far the fields before and after are apart.
    pub(crate) moved: u32,
}

/// The samples a [`Tally`] is wide; the last one in a line is up to twice as wide.
pub(crate) const TILE: usize = 32;

/// How far a sample may stand out before it counts, in steps of 8 bits: coding noise.
pub(crate) const NOISE: u32 = 3;

/// Adds a missing line's samples from `from` on to the tallies they fall in: `own` is the field's
/// lines three above, one above and one below.
pub(crate) fn tally<S: Sample>(
    from: usize,
    own: [&[S]; 3],
    [before, after]: [&[S]; 2],
    tallies: &mut [Tally],
) {
    let last = tallies.len().saturating_sub(1);
    let lines = own[0].iter().zip(own[1]).zip(own[2]).zip(before).zip(after);
    for (x, ((((far, up), down), before), after)) in lines.enumerate().skip(from) {
        let [far, up, down, before, after] = [far, up, down, before, after].map(|s| s.int());
        let out = |v: i32, a: i32, b: i32| {
            let out = (a.min(b) - v).max(v - a.max(b)).max(0);
            (out as u32 >> S::FINER).saturating_sub(NOISE)
        };
        if let Some(tally) = tallies.get_mut((x / TILE).min(last)) {
            tally.after += out(after, up, down);
            tally.before += out(before, up, down);
            tally.own += out(up, far, down);
            tally.moved += before.abs_diff(after) >> S::FINER;
        }
    }
}

/// How far a field's samples are from the lines above and below them in a part of a picture, over them
/// and under them apart, added up in steps of 8 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Lean {
    /// From the line above.
    pub(crate) above: [u32; 2],
    /// From the line below.
    pub(crate) below: [u32; 2],
}

/// Adds a line of `field` to the parts its samples fall in, those where the picture moves: where it or
/// the line above or below it, all three in `now`, differs from the same one of another picture,
/// `other`.
pub(crate) fn lean<S: Sample>(field: &[S], now: [&[S]; 3], other: [&[S]; 3], leans: &mut [Lean]) {
    let last = leans.len().saturating_sub(1);
    let lines = now[0].iter().zip(now[1]).zip(now[2]);
    let others = other[0].iter().zip(other[1]).zip(other[2]);
    for (x, ((field, ((a, b), c)), ((d, e), f))) in field.iter().zip(lines).zip(others).enumerate()
    {
        let apart = |(a, b): (&S, &S)| a.int().abs_diff(b.int()) >> S::FINER;
        if [(a, d), (b, e), (c, f)]
            .into_iter()
            .all(|pair| apart(pair) <= NOISE)
        {
            continue;
        }
        if let Some(lean) = leans.get_mut((x / TILE).min(last)) {
            for (sums, line) in [(&mut lean.above, a), (&mut lean.below, c)] {
                let [over, under] = sums;
                let side = if field.int() > line.int() {
                    over
                } else {
                    under
                };
                *side += apart((field, line));
            }
        }
    }
}
