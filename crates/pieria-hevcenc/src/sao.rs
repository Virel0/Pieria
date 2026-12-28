//! Sample adaptive offset (ITU-T H.265, 7.3.8.3 and 8.7.3): each coding tree block may add
//! offsets to the samples of a plane that are lower or higher than their two neighbours along
//! a line (edge offsets), chosen from the deblocked samples by the squared error they save
//! against their bits. The specification's other kind, offsets to bands of values, saved
//! nothing more (`docs/decisions/hevc-cpu-encoder.md`).

use crate::cabac::{BIT, Bins, Contexts, Counter};
use crate::picture::Picture;
use crate::plane::Strip;
use crate::sample::Sample;
use crate::tables::contexts::ctx;
use crate::trial::Lambda;

mod lines;

use lines::{AHEAD, Reach, Sum, Sums};
pub(crate) use lines::{offset_twin, sorted_twin};

/// What a plane's block adds to its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Plan {
    /// The line its samples are compared along (`SaoEoClass`): across, down, or down one of
    /// the diagonals. None if nothing is added.
    pub(crate) class: Option<u8>,
    /// What is added to those lower than both neighbours, lower than one and like the other,
    /// higher than one, and higher than both.
    pub(crate) by: [i8; 4],
}

/// What a coding tree block adds to the samples of luma, Cb and Cr. The chroma planes share
/// their line.
pub(crate) type Offsets = [Plan; 3];

/// Where a block's offsets come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Its own syntax.
    Own,
    /// The block to the left.
    Left,
    /// The block above.
    Above,
}

/// The offsets of the blocks to the left and above, where there are such blocks.
pub(crate) type Near = [Option<Offsets>; 2];

/// The largest offset for samples of `depth` bits.
fn largest(depth: u32) -> i32 {
    (1 << (depth.min(10) - 5)) - 1
}

/// `sao( )` (7.3.8.3) for `offsets` as they come from `source`.
fn write<B: Bins>(b: &mut B, near: &Near, source: Source, offsets: &Offsets, depth: u32) {
    if near[0].is_some() {
        b.decision(ctx::SAO_MERGE, source == Source::Left);
    }
    if near[1].is_some() && source != Source::Left {
        b.decision(ctx::SAO_MERGE, source == Source::Above);
    }
    if source != Source::Own {
        return;
    }
    let most = largest(depth);
    for (p, plan) in offsets.iter().enumerate() {
        if p < 2 {
            b.decision(ctx::SAO_TYPE, plan.class.is_some());
        }
        let Some(class) = plan.class else {
            continue;
        };
        if p < 2 {
            // Edges, not bands.
            b.bypass(true);
        }
        for by in plan.by.map(|v| i32::from(v).abs()) {
            (0..by).for_each(|_| b.bypass(true));
            if by < most {
                b.bypass(false);
            }
        }
        if p < 2 {
            b.bypass_bits(u32::from(class), 2);
        }
    }
}

/// What a sum's samples lose, less than nothing if they gain, in 256ths of a squared
/// difference by `by`.
fn change(sum: Sum, by: i32) -> i64 {
    let by = i64::from(by);
    (by * by * i64::from(sum.count) - 2 * by * i64::from(sum.above)) << 8
}

/// What choosing offsets weighs.
#[derive(Debug, Clone, Copy)]
struct Price {
    /// A bit, in 256ths of a squared difference.
    bit: i64,
    /// The largest offset.
    most: i32,
}

impl Price {
    /// What `bits` (in [`BIT`]s) cost.
    fn of(&self, bits: u64) -> i64 {
        self.bit * bits as i64 / BIT as i64
    }

    /// The offset above 0 (`up`) or below it that costs the least for `sum`, and its cost.
    fn best(&self, sum: Sum, up: bool) -> (i8, i64) {
        let mut best = (0, self.bit);
        if sum.count == 0 || (sum.above > 0) != up {
            return best;
        }
        let mean = (sum.above.abs() + sum.count / 2) / sum.count;
        for size in 1..=mean.min(self.most) {
            let by = size * sum.above.signum();
            let bits = i64::from(size + i32::from(size < self.most));
            let cost = change(sum, by) + self.bit * bits;
            if cost < best.1 {
                best = (by as i8, cost);
            }
        }
        best
    }

    /// The best offsets for `planes`, which share their line, where using none costs `off`
    /// and using any `on` before themselves.
    fn plans<const N: usize>(&self, planes: [&Sums; N], [off, on]: [i64; 2]) -> [Plan; N] {
        let mut best = ([Plan::default(); N], off);
        for class in 0..4u8 {
            // Three bits: edges, and along which line.
            let mut cost = on + 3 * self.bit;
            let plans = planes.map(|sums| {
                let sums = sums.get(usize::from(class)).copied().unwrap_or_default();
                let mut by = [0; 4];
                for (k, (by, sum)) in by.iter_mut().zip(sums).enumerate() {
                    let (offset, price) = self.best(sum, k < 2);
                    *by = offset;
                    cost += price;
                }
                let class = Some(class);
                Plan { class, by }
            });
            if cost < best.1 {
                best = (plans, cost);
            }
        }
        best.0
    }
}

/// What `offsets` change in the squared error of the block whose planes' sums are `sums`.
fn gain(sums: &[Sums; 3], offsets: &Offsets) -> i64 {
    let planes = sums.iter().zip(offsets).filter_map(|(sums, plan)| {
        let sums = sums.get(usize::from(plan.class?))?;
        let each = sums.iter().zip(plan.by);
        Some(each.map(|(&s, by)| change(s, by.into())).sum::<i64>())
    });
    planes.sum()
}

/// A row of a picture, deblocked, whose blocks' offsets are to be chosen or added.
#[derive(Debug)]
pub(crate) struct Around<'a, T> {
    /// The picture.
    pub(crate) pic: &'a Picture<T>,
    /// Which row it is.
    pub(crate) number: usize,
    /// The row below, deblocked too, if there is one.
    pub(crate) below: Option<&'a Strip<T>>,
}

impl<T: Sample> Around<'_, T> {
    /// The picture's samples across in plane `p`, its first line of the row's, and how many
    /// it has there.
    fn size(&self, p: usize) -> [usize; 3] {
        let (shape, shift) = (&self.pic.shape, usize::from(p > 0));
        let top = self.number << shape.ctu_log2;
        let lines = (shape.coded[1] - top).min(1 << shape.ctu_log2);
        [shape.coded[0] >> shift, top >> shift, lines >> shift]
    }

    /// The first line of plane `p` of the row below; nothing under the last row.
    fn next(&self, p: usize) -> &[T] {
        let plane = self.below.and_then(|strip| strip.planes.get(p));
        plane.map_or(&[][..], |plane| plane.line(1))
    }

    /// Chooses the offsets of the row's block `column`, whose samples are in `strip` after
    /// the last line of the row above, writes them to `b` and gives them and
    /// their bits (in [`BIT`]s). The block was quantised with `qp`; without one it has none.
    /// `near` has the neighbours', and `b` starts from `contexts`.
    pub(crate) fn choose<B: Bins>(
        &self,
        strip: &Strip<T>,
        (column, qp): (usize, Option<u8>),
        near: &Near,
        contexts: &Contexts,
        b: &mut B,
    ) -> (Offsets, u64) {
        let depth = self.pic.shape.depth;
        let Some(qp) = qp else {
            write(b, near, Source::Own, &Offsets::default(), depth);
            return (Offsets::default(), 0);
        };
        let price = Price {
            // A bit at a quarter of its price elsewhere, as what is saved here is saved in the
            // pictures predicted from this one too.
            bit: Lambda::new(qp, depth).mode as i64 / 4,
            most: largest(depth),
        };
        let mut sums = [Sums::default(); 3];
        for (p, sums) in sums.iter_mut().enumerate() {
            self.sum(strip, p, column, sums);
        }
        let first = [false, true].map(|used| {
            let mut counter = Counter::new(*contexts);
            counter.decision(ctx::SAO_TYPE, used);
            price.of(counter.bits)
        });
        let [luma, cb, cr] = &sums;
        let [y] = price.plans([luma], first);
        let [u, v] = price.plans([cb, cr], first);
        let own = [y, u, v];
        let mut best = (Source::Own, own, i64::MAX, 0);
        for (source, offsets) in [
            (Source::Own, Some(own)),
            (Source::Left, near[0]),
            (Source::Above, near[1]),
        ] {
            let Some(offsets) = offsets else {
                continue;
            };
            let mut counter = Counter::new(*contexts);
            write(&mut counter, near, source, &offsets, depth);
            let cost = gain(&sums, &offsets) + price.of(counter.bits);
            if cost < best.2 {
                best = (source, offsets, cost, counter.bits);
            }
        }
        write(b, near, best.0, &best.1, depth);
        (best.1, best.3)
    }

    /// Adds the samples of plane `p` of block `column` to `sums`.
    fn sum(&self, strip: &Strip<T>, p: usize, column: usize, sums: &mut Sums) {
        let [wide, top, lines] = self.size(p);
        let (Some(plane), Some(source)) = (strip.planes.get(p), self.pic.source.planes.get(p))
        else {
            return;
        };
        let pad = Strip::<T>::pad(p);
        let n = (1usize << self.pic.shape.ctu_log2) >> usize::from(p > 0);
        let from = column * n;
        let reach = Reach {
            from,
            to: (from + n).min(wide),
            wide,
        };
        for y in 0..lines {
            let last = y + 1 == lines;
            let next = if last {
                self.next(p)
            } else {
                plane.line(y + 2)
            };
            let above = if top + y == 0 { &[] } else { plane.line(y) };
            let around = [above, plane.line(y + 1), next]
                .map(|line| line.get(pad - AHEAD..).unwrap_or_default());
            let source = source.line(top + y);
            lines::sum(sums, source, around, reach);
        }
    }

    /// Adds `offsets`, one a block, to the row's samples in `strip`.
    pub(crate) fn add(&self, strip: &mut Strip<T>, offsets: &[Offsets]) {
        for (p, plane) in strip.planes.iter_mut().enumerate() {
            let plans = |o: &Offsets| o.get(p).copied().unwrap_or_default();
            if offsets.iter().all(|o| plans(o).class.is_none()) {
                continue;
            }
            let [wide, top, lines] = self.size(p);
            let pad = Strip::<T>::pad(p);
            let n = (1usize << self.pic.shape.ctu_log2) >> usize::from(p > 0);
            let stride = plane.stride;
            // The line above and the line itself as they were deblocked.
            let mut above = plane.line(0).to_vec();
            let mut line = above.clone();
            for y in 0..lines {
                let (before, after) = plane.data.split_at_mut((y + 2) * stride);
                let Some(out) = before.get_mut((y + 1) * stride..) else {
                    return;
                };
                line.copy_from_slice(out);
                let next = if y + 1 == lines {
                    self.next(p)
                } else {
                    after.get(..stride).unwrap_or_default()
                };
                let above_it = if top + y == 0 { &[][..] } else { &above };
                let around =
                    [above_it, &line, next].map(|line| line.get(pad - AHEAD..).unwrap_or_default());
                let out = out.get_mut(pad..).unwrap_or_default();
                for (column, offsets) in offsets.iter().enumerate() {
                    let reach = Reach {
                        from: column * n,
                        to: ((column + 1) * n).min(wide),
                        wide,
                    };
                    lines::add(plans(offsets), around, reach, self.pic.shape.depth, out);
                }
                std::mem::swap(&mut above, &mut line);
            }
        }
    }
}

#[cfg(test)]
mod tests;
