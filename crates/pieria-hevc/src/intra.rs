//! Intra sample prediction (ITU-T H.265, 8.4.4.2): the neighbouring samples gathered,
//! substituted where they may not be used and smoothed, then the planar, DC and angular
//! predictors, written in the block's place.

use std::ops::Range;

use crate::inter::put::Target;
use crate::picture::Cell;
use crate::plane::{Sample, lines_mut, of_either};
use crate::simd;
use crate::slice::SliceDecoder;
use crate::tools::Tool;

/// `intraPredAngle` for modes 2 to 34 (table 8-5).
const ANGLE: [i32; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];

/// `invAngle` for modes 11 to 25 (table 8-6).
const INVERSE_ANGLE: [i32; 15] = [
    -4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096,
];

/// The samples around a block `n` across, in one line: from p[−1][2n − 1] up the left side to
/// the corner p[−1][−1] at `2n`, then along the top to p[2n − 1][−1] at `4n`.
#[derive(Debug, Clone)]
pub(crate) struct Around {
    pub(crate) line: [u16; 129],
    pub(crate) n: usize,
}

impl Around {
    /// The samples up the left side from p[−1][2n − 1] to p[−1][0], the corner, and those
    /// along the top.
    #[inline]
    fn sides(&self) -> (&[u16], u16, &[u16]) {
        let (left, rest) = self.line.split_at((2 * self.n).min(64));
        let (&corner, top) = rest.split_first().unwrap_or((&0, &[]));
        (left, corner, top.get(..2 * self.n).unwrap_or_default())
    }

    /// Takes the `count` samples up the left side that are there from `column`, which starts
    /// with p[−1][0], lines `stride` apart.
    #[inline(always)]
    fn up<S: Sample>(&mut self, column: &[S], stride: usize, count: usize) {
        let middle = 2 * self.n;
        let to = self.line.get_mut(middle - count..middle);
        let mut rows = column;
        for s in to.unwrap_or_default().iter_mut().rev() {
            *s = rows.first().map_or(0, |v| v.int() as u16);
            rows = rows.get(stride..).unwrap_or_default();
        }
    }

    /// Takes the corner and the `count` samples along the top that are there, a multiple of
    /// four, from `line`, the whole line of the plane above the block, which starts at `x` of it.
    #[inline(always)]
    fn along<S: Sample>(&mut self, line: &[S], x: usize, count: usize) {
        let Some((corner, to)) = self
            .line
            .get_mut(2 * self.n..)
            .and_then(|l| l.split_first_mut())
        else {
            return;
        };
        if let Some(v) = x.checked_sub(1).and_then(|x| line.get(x)) {
            *corner = v.int() as u16;
        }
        let from = line.get(x..x + count).unwrap_or_default();
        let ((eights, rest), (to, to_rest)) = (from.as_chunks::<8>(), to.as_chunks_mut::<8>());
        let four = rest.first_chunk::<4>();
        let last = to.get_mut(eights.len()).and_then(|t| t.first_chunk_mut());
        if let (Some(four), Some(to)) = (four, last.or(to_rest.first_chunk_mut::<4>())) {
            *to = four.map(|v| v.int() as u16);
        }
        for (to, eight) in to.iter_mut().zip(eights) {
            *to = eight.map(|v| v.int() as u16);
        }
    }

    /// Fills each side past its first `left` or `top` samples, which are there, as is the
    /// corner, from the last of them: what [`Around::substitute`] does then.
    #[inline(always)]
    fn extend(&mut self, left: usize, top: usize) {
        let (n, middle) = (self.n, 2 * self.n);
        if left < middle {
            let value = self.line.get(middle - left).copied().unwrap_or(0);
            let to = self.line.get_mut(..middle - left).unwrap_or_default();
            fours(to, value);
        }
        if top < middle {
            let value = self.line.get(middle + top).copied().unwrap_or(0);
            let to = self.line.get_mut(middle + 1 + top..4 * n + 1);
            fours(to.unwrap_or_default(), value);
        }
    }

    /// Fills the samples not `available` from the nearest available one before them, or the
    /// first available one after (8.4.4.2.2); with none available, every sample is mid-grey.
    pub(crate) fn substitute(&mut self, available: &[bool; 129], bit_depth: u32) {
        let count = 4 * self.n + 1;
        let Some(first) = available.iter().take(count).position(|&a| a) else {
            self.line.fill(1 << (bit_depth - 1));
            return;
        };
        let mut last = self.line.get(first).copied().unwrap_or(0);
        for (s, &a) in self.line.iter_mut().zip(available).take(count) {
            if a {
                last = *s;
            } else {
                *s = last;
            }
        }
    }

    /// Fills the samples in `gaps`, which come in order and aren't available, as
    /// [`Around::substitute`] does.
    fn bridge(&mut self, gaps: [Range<usize>; 5], bit_depth: u32) {
        let count = 4 * self.n + 1;
        // Where the first available sample is.
        let mut first = 0;
        for gap in &gaps {
            if gap.start == first {
                first = gap.end;
            }
        }
        if first >= count {
            self.line.fill(1 << (bit_depth - 1));
            return;
        }
        let start = 0..first;
        for gap in std::iter::once(start).chain(gaps.into_iter().filter(|g| g.start >= first)) {
            let from = gap.start.checked_sub(1).unwrap_or(gap.end);
            let value = self.line.get(from).copied().unwrap_or(0);
            self.line.get_mut(gap).unwrap_or_default().fill(value);
        }
    }

    /// Smooths the samples (8.4.4.2.3): with `strong`, each side a ramp between its ends, if
    /// both sides are flat enough; else every sample but the two ends with its neighbours.
    /// Says whether the strong filter ran.
    pub(crate) fn smooth(&mut self, strong: bool, bit_depth: u32) -> bool {
        let n = self.n;
        let (left, corner, top) = self.sides();
        let corner = i32::from(corner);
        let ends = [left.first(), top.last()].map(|s| s.map_or(0, |&s| i32::from(s)));
        let middles = [left.get(n), top.get(n - 1)].map(|s| s.map_or(0, |&s| i32::from(s)));
        let flat = |end: i32, middle: i32| (corner + end - 2 * middle).abs() < 1 << (bit_depth - 5);
        if strong && flat(ends[0], middles[0]) && flat(ends[1], middles[1]) {
            let (left, right) = self.line.split_at_mut(64);
            let ramp = |i: i32, end: i32| (((64 - i) * corner + i * end + 32) >> 6) as u16;
            for ((i, l), t) in (0..64)
                .zip(left.iter_mut().rev())
                .zip(right.iter_mut().skip(1))
            {
                (*l, *t) = (ramp(i + 1, ends[0]), ramp(i + 1, ends[1]));
            }
            return true;
        }
        let before = self.line;
        for (s, near) in self
            .line
            .iter_mut()
            .skip(1)
            .zip(before.array_windows())
            .take(4 * n - 1)
        {
            // 16 bits hold the sum of samples of 10 bits.
            let [a, b, c] = *near;
            *s = (a + 2 * b + c + 2) >> 2;
        }
        false
    }

    /// Writes the block predicted in `mode` (8.4.4.2.4 to 8.4.4.2.6) to `to`; `edge` says
    /// whether the DC, horizontal and vertical modes filter their first line and column (luma
    /// blocks under 32 samples).
    pub(crate) fn predict<S: Sample>(
        &self,
        mode: u8,
        edge: bool,
        bit_depth: u32,
        to: Target<'_, S>,
    ) {
        match self.n {
            4 => self.sized::<S, 4>(mode, edge, bit_depth, to),
            8 => self.sized::<S, 8>(mode, edge, bit_depth, to),
            16 => self.sized::<S, 16>(mode, edge, bit_depth, to),
            _ => self.sized::<S, 32>(mode, edge, bit_depth, to),
        }
    }

    /// [`Around::predict`] for blocks of `N`, a size known as the code is compiled.
    fn sized<S: Sample, const N: usize>(
        &self,
        mode: u8,
        edge: bool,
        bit_depth: u32,
        to: Target<'_, S>,
    ) {
        match mode {
            0 => self.planar(block::<S, N>(to)),
            1 => self.dc(edge, block::<S, N>(to)),
            _ => self.angular::<S, N>(mode, edge, (1 << bit_depth) - 1, to),
        }
    }

    /// The `N` samples along the top, and those down the left side, from the corner on.
    #[inline(always)]
    fn nearest<const N: usize>(&self) -> [[u16; N]; 2] {
        let (left, _, top) = self.sides();
        let top = top.first_chunk::<N>().copied().unwrap_or([0; N]);
        let mut left = left.last_chunk::<N>().copied().unwrap_or([0; N]);
        left.reverse();
        [top, left]
    }

    /// The planar mode, 0 (8.4.4.2.4).
    #[inline(always)]
    fn planar<'a, S: Sample + 'a, const N: usize>(
        &self,
        out: impl Iterator<Item = &'a mut [S; N]>,
    ) {
        let shift = N.trailing_zeros() + 1;
        let (left, _, top) = self.sides();
        let bottom = left.get(N - 1).copied().unwrap_or(0);
        let right = top.get(N).copied().unwrap_or(0);
        let [top, left] = self.nearest::<N>();
        // Every sum is of weights that add to 2N, 64 at most, times samples of 10 bits at most,
        // and N: 65504, which 16 bits hold.
        for (y, (line, &left)) in (0..N as u16).zip(out.zip(&left)) {
            let down = N as u16 - 1 - y;
            // What doesn't change along the line, and the rounding.
            let level = (y + 1) * bottom + N as u16;
            let mut samples = [S::default(); N];
            for (x, (s, &top)) in (0..N as u16).zip(samples.iter_mut().zip(&top)) {
                let across = (N as u16 - 1 - x) * left + (x + 1) * right;
                *s = S::from_short(((across + down * top + level) >> shift) as i16);
            }
            *line = samples;
        }
    }

    /// The DC mode, 1 (8.4.4.2.5).
    #[inline(always)]
    fn dc<'a, S: Sample + 'a, const N: usize>(
        &self,
        edge: bool,
        mut out: impl Iterator<Item = &'a mut [S; N]>,
    ) {
        let [top, left] = self.nearest::<N>();
        // 64 samples of 10 bits at most, and N.
        let sum = top.iter().chain(&left).sum::<u16>() + N as u16;
        let dc = i32::from(sum >> (N.trailing_zeros() + 1));
        let level = [S::new(dc); N];
        if !edge {
            out.for_each(|line| *line = level);
            return;
        }
        let beside = |s: u16| S::new((i32::from(s) + 3 * dc + 2) >> 2);
        if let Some(line) = out.next() {
            *line = top.map(beside);
            if let (Some(s), Some(&l), Some(&t)) = (line.first_mut(), left.first(), top.first()) {
                *s = S::new((i32::from(l) + 2 * dc + i32::from(t) + 2) >> 2);
            }
        }
        for (line, &l) in out.zip(left.iter().skip(1)) {
            *line = level;
            if let Some(s) = line.first_mut() {
                *s = beside(l);
            }
        }
    }

    /// The angular modes, 2 to 34 (8.4.4.2.6). The horizontal ones, 2 to 17, are the vertical
    /// ones with the two sides, and then the block's lines and columns, swapped.
    fn angular<S: Sample, const N: usize>(
        &self,
        mode: u8,
        edge: bool,
        most: i32,
        to: Target<'_, S>,
    ) {
        let angle = ANGLE
            .get(usize::from(mode).wrapping_sub(2))
            .copied()
            .unwrap_or(0);
        let vertical = mode >= 18;
        // `ref`, from ref[ −N ] on: the main side from the corner on, and before it the
        // samples of the other side the angle reaches.
        let mut main = [0u16; 32 + 65];
        let (left, corner, top) = self.sides();
        let (before, from) = main.split_at_mut(N);
        let [near_top, near_left] = self.nearest::<N>();
        let other = if vertical { near_left } else { near_top };
        if let Some((first, from)) = from.split_first_mut() {
            *first = corner;
            // An angle of 0 or less reads no further than N samples from the corner.
            if angle <= 0 {
                if let Some(from) = from.first_chunk_mut::<N>() {
                    *from = if vertical { near_top } else { near_left };
                }
            } else if vertical {
                from.iter_mut().zip(top).for_each(|(s, &t)| *s = t);
            } else {
                from.iter_mut()
                    .zip(left.iter().rev())
                    .for_each(|(s, &l)| *s = l);
            }
        }
        if angle < 0 {
            let inverse = INVERSE_ANGLE
                .get(usize::from(mode).wrapping_sub(11))
                .copied()
                .unwrap_or(0);
            let reached = (-(N as i32 * angle) >> 5) as usize;
            for (i, s) in (1..=reached as i32).zip(before.iter_mut().rev()) {
                // The place counts from the corner, before the first of `other`: from 2 up.
                let at = ((-i * inverse + 128) >> 8) as usize;
                *s = other.get(at.wrapping_sub(1)).copied().unwrap_or(corner);
            }
        }
        let Target { data, at, stride } = to;
        let to = Target {
            data: &mut *data,
            at,
            stride,
        };
        simd::angular::<S, N>(&main, angle, !vertical, to);
        if edge && angle == 0 {
            // The first column of mode 26, or line of mode 10, follows the other side's slope.
            let first = main.get(N + 1).map_or(0, |&s| i32::from(s));
            let slope = |s: u16| {
                let v = first + ((i32::from(s) - i32::from(corner)) >> 1);
                S::new(v.clamp(0, most))
            };
            let mut lines = block::<S, N>(Target { data, at, stride });
            if vertical {
                for (line, &o) in lines.zip(&other) {
                    if let Some(s) = line.first_mut() {
                        *s = slope(o);
                    }
                }
            } else if let Some(line) = lines.next() {
                *line = other.map(slope);
            }
        }
    }
}

/// Fills `to`, a multiple of four long, with `value`.
#[inline(always)]
fn fours(to: &mut [u16], value: u16) {
    for four in to.as_chunks_mut::<4>().0 {
        *four = [value; 4];
    }
}

/// The `N` lines of the block at `to`.
#[inline(always)]
fn block<S: Sample, const N: usize>(to: Target<'_, S>) -> impl Iterator<Item = &mut [S; N]> {
    let lines = lines_mut(to.data, to.at, to.stride, N).take(N);
    lines.filter_map(|l| l.first_chunk_mut::<N>())
}

/// Writes an angular mode's block, its lines and columns `swapped` for a horizontal one, from
/// `refs`, `ref` from ref[ −N ] on. The twin of [`simd::angular`].
pub(crate) fn angular<S: Sample, const N: usize>(
    refs: &[u16; 97],
    angle: i32,
    swapped: bool,
    to: Target<'_, S>,
) {
    let mut out = [[S::default(); N]; N];
    if swapped {
        let mut turned = out;
        along(refs, angle, &mut turned);
        transpose(&turned, &mut out);
    } else {
        along(refs, angle, &mut out);
    }
    for (to, line) in block::<S, N>(to).zip(&out) {
        *to = *line;
    }
}

/// The lines of an angular mode's block: line `y` reads `refs`, `ref` from ref[ −N ] on, at
/// (`y` + 1) * `angle` thirty-seconds of a sample further than the line's own places.
#[inline(always)]
fn along<S: Sample, const N: usize>(refs: &[u16; 97], angle: i32, out: &mut [[S; N]; N]) {
    for (y, line) in (1..).zip(out) {
        let (idx, fact) = ((y * angle) >> 5, (y * angle) & 31);
        let from = (N as i32 + 1 + idx) as usize;
        let near = refs.get(from..).unwrap_or_default();
        let Some(a) = near.first_chunk::<N>() else {
            continue;
        };
        if fact == 0 {
            *line = a.map(|a| S::from_short(a as i16));
            continue;
        }
        let Some(b) = near.get(1..).and_then(|n| n.first_chunk::<N>()) else {
            continue;
        };
        for (s, (&a, &b)) in line.iter_mut().zip(a.iter().zip(b)) {
            // Below 2^15 with samples of 10 bits, so 16-bit lanes hold it.
            let sum = (32 - fact) as u16 * a + fact as u16 * b + 16;
            *s = S::from_short((sum >> 5) as i16);
        }
    }
}

/// Swaps the lines and columns of a block.
#[inline(always)]
fn transpose<S: Sample, const N: usize>(block: &[[S; N]; N], out: &mut [[S; N]; N]) {
    for (y, line) in block.iter().enumerate() {
        for (to, &s) in out.iter_mut().zip(line) {
            if let Some(to) = to.get_mut(y) {
                *to = s;
            }
        }
    }
}

impl SliceDecoder<'_> {
    /// Predicts the block at (`x`, `y`) of component `c`, `1 << log2` of its samples across,
    /// in intra `mode`, from the samples decoded around it.
    pub(crate) fn predict_intra(&mut self, c: usize, x: usize, y: usize, log2: u32, mode: u8) {
        let n = 1usize << log2;
        let depth = self.p.bit_depth;
        let distance = (i32::from(mode) - 26)
            .abs()
            .min((i32::from(mode) - 10).abs());
        let threshold = match n {
            8 => 7,
            16 => 1,
            _ => 0,
        };
        let smooth = c == 0 && mode != 1 && n != 4 && distance > threshold;
        // The DC mode, and those between straight across and straight down, read no further than
        // the block's own columns and lines, but for smoothing, which reads one sample more.
        let far = smooth || !matches!(mode, 1 | 10..=26);
        // The room is lent, as filling it with zeros for each block takes longer than most fill it.
        let empty = || Box::new(Around { line: [0; 129], n });
        let mut around = self.scratch.around.take().unwrap_or_else(empty);
        around.n = n;
        self.gather(&mut around, c, x, y, far);
        if smooth {
            let strong = self.sps.strong_intra_smoothing_enabled && n == 32;
            let tool = if around.smooth(strong, depth) {
                Tool::IntraStrong
            } else {
                Tool::IntraSmoothed
            };
            self.tools.hit(tool);
        }
        if let Some(plane) = self.pic.planes.get_mut(c) {
            let (at, stride) = (plane.at(x, y), plane.width);
            of_either!(&mut plane.samples, d => {
                let to = Target { data: d, at, stride };
                around.predict(mode, c == 0 && n < 32, depth, to);
            });
        }
        self.scratch.around = Some(around);
        self.count_intra(mode, n);
    }

    /// Takes the samples `around` the block at (`x`, `y`) of component `c`, those that may not be
    /// used filled in (8.4.4.2.2). Without `far`, those beyond the block's own columns and lines
    /// may hold anything.
    fn gather(&mut self, around: &mut Around, c: usize, x: usize, y: usize, far: bool) {
        let (sub, n) = (usize::from(c > 0), around.n);
        let Some(plane) = self.pic.planes.get(c) else {
            return;
        };
        // Whether the sample at (`sx`, `sy`) of the component is decoded and in the slice and
        // tile.
        let there = |sx: usize, sy: usize| {
            self.available(x << sub, y << sub, (sx << sub) as i32, (sy << sub) as i32)
        };
        // The blocks of `n` around are each one of the quadtree's, so decoded whole or not at
        // all: how many samples there are to use below left, left, above and above right. Those
        // left and above in the same coding tree block are always there.
        let mask = (1usize << (self.p.ctb_log2 - sub as u32)) - 1;
        let (in_x, in_y) = (x & mask != 0, y & mask != 0);
        let left = in_x || (x > 0 && there(x - 1, y));
        let top = in_y || (y > 0 && there(x, y - 1));
        let corner = (in_x && in_y) || (x > 0 && y > 0 && there(x - 1, y - 1));
        let whole = left && top && corner && !self.pps.constrained_intra_pred;
        // Those further on also fill in for nearer ones that aren't there.
        let far = far || !whole;
        // A row of coding tree blocks further down is decoded later.
        let below = far && x > 0 && (y + n) & mask != 0 && there(x - 1, y + n);
        let right = far && y > 0 && there(x + n, y - 1);
        let below = if below {
            n.min(plane.height - y - n)
        } else {
            0
        };
        let right = if right { n.min(plane.width - x - n) } else { 0 };
        if left {
            let at = plane.at(x - 1, y);
            of_either!(&plane.samples, d => {
                around.up(d.get(at..).unwrap_or_default(), plane.width, n + below);
            });
        }
        if y > 0 {
            let (above, at) = self.pic.undeblocked(c, y - 1, self.p.ctb_log2 - sub as u32);
            of_either!(above, d => {
                around.along(d.get(at..at + plane.width).unwrap_or_default(), x, n + right);
            });
        }
        if whole {
            if far {
                around.extend(n + below, n + right);
            }
            return;
        }
        let none = |there: bool| if there { 0 } else { n };
        let gaps = [
            0..n - below,
            n..n + none(left),
            2 * n..2 * n + usize::from(!corner),
            2 * n + 1..2 * n + 1 + none(top),
            3 * n + 1 + right..4 * n + 1,
        ];
        if self.pps.constrained_intra_pred {
            let mut available = [true; 129];
            for gap in gaps {
                available.get_mut(gap).unwrap_or_default().fill(false);
            }
            self.hide_inter(&mut available, [x, y], sub, n);
            around.substitute(&available, self.p.bit_depth);
        } else if gaps.iter().any(|g| !g.is_empty()) {
            around.bridge(gaps, self.p.bit_depth);
        }
    }

    /// Takes out of the `available` samples around a block those that aren't intra predicted,
    /// which constrained intra prediction may not use.
    fn hide_inter(
        &mut self,
        available: &mut [bool; 129],
        [x, y]: [usize; 2],
        sub: usize,
        n: usize,
    ) {
        let mut hidden = false;
        for (i, a) in available
            .iter_mut()
            .enumerate()
            .take(4 * n + 1)
            .filter(|(_, a)| **a)
        {
            let (sx, sy) = if i < 2 * n {
                (x.wrapping_sub(1), y + 2 * n - 1 - i)
            } else {
                ((x + i).wrapping_sub(2 * n + 1), y.wrapping_sub(1))
            };
            if !self.pic.cell(sx << sub, sy << sub).has(Cell::INTRA) {
                (*a, hidden) = (false, true);
            }
        }
        if hidden {
            self.tools.hit(Tool::ConstrainedIntra);
        }
    }

    fn count_intra(&mut self, mode: u8, n: usize) {
        self.tools.hit(match mode {
            0 => Tool::IntraPlanar,
            1 => Tool::IntraDc,
            _ => Tool::IntraAngular,
        });
        self.tools.hit(match n {
            4 => Tool::Intra4,
            8 => Tool::Intra8,
            16 => Tool::Intra16,
            _ => Tool::Intra32,
        });
    }
}

#[cfg(test)]
mod tests;
