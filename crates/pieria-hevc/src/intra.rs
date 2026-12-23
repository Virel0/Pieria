//! Intra sample prediction (ITU-T H.265, 8.4.4.2): the neighbouring samples gathered,
//! substituted where they may not be used and smoothed, then the planar, DC and angular
//! predictors, written in the block's place.

use crate::picture::Cell;
use crate::plane::{Sample, lines_mut, of_either};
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
            let [a, b, c] = near.map(u32::from);
            *s = ((a + 2 * b + c + 2) >> 2) as u16;
        }
        false
    }

    /// The block predicted in `mode` (8.4.4.2.4 to 8.4.4.2.6), a line after another in `out`;
    /// `edge` says whether the DC, horizontal and vertical modes filter their first line and
    /// column (luma blocks under 32 samples).
    pub(crate) fn predict<S: Sample>(&self, mode: u8, edge: bool, bit_depth: u32, out: &mut [S]) {
        match mode {
            0 => self.planar(out),
            1 => self.dc(edge, out),
            _ => self.angular(mode, edge, (1 << bit_depth) - 1, out),
        }
    }

    /// The planar mode, 0 (8.4.4.2.4).
    fn planar<S: Sample>(&self, out: &mut [S]) {
        let n = self.n;
        let shift = n.trailing_zeros() + 1;
        let (left, _, top) = self.sides();
        let (bottom_left, left) = left.split_at(n);
        let bottom = bottom_left.last().copied().unwrap_or(0);
        let right = top.get(n).copied().unwrap_or(0);
        let lines = out.chunks_exact_mut(n).zip(left.iter().rev());
        // Every sum is of weights that add to 2n, 64 at most, times samples of 10 bits at most,
        // and n: 65504, which 16 bits hold.
        for (y, (line, &left)) in (0..n as u16).zip(lines) {
            let down = n as u16 - 1 - y;
            // What doesn't change along the line, and the rounding.
            let level = (y + 1) * bottom + n as u16;
            for (x, (s, &top)) in (0..n as u16).zip(line.iter_mut().zip(top)) {
                let across = (n as u16 - 1 - x) * left + (x + 1) * right;
                *s = S::from_short(((across + down * top + level) >> shift) as i16);
            }
        }
    }

    /// The DC mode, 1 (8.4.4.2.5).
    fn dc<S: Sample>(&self, edge: bool, out: &mut [S]) {
        let n = self.n;
        let (left, _, top) = self.sides();
        let left = left.get(n..).unwrap_or_default();
        let sum: i32 = left
            .iter()
            .chain(top.iter().take(n))
            .map(|&s| i32::from(s))
            .sum();
        let dc = (sum + n as i32) >> (n.trailing_zeros() + 1);
        out.iter_mut().take(n * n).for_each(|s| *s = S::new(dc));
        if !edge {
            return;
        }
        for (s, &t) in out.iter_mut().zip(top).take(n) {
            *s = S::new((i32::from(t) + 3 * dc + 2) >> 2);
        }
        for (line, &l) in out.chunks_exact_mut(n).zip(left.iter().rev()) {
            if let Some(s) = line.first_mut() {
                *s = S::new((i32::from(l) + 3 * dc + 2) >> 2);
            }
        }
        if let (Some(s), Some(&l), Some(&t)) = (out.first_mut(), left.last(), top.first()) {
            *s = S::new((i32::from(l) + 2 * dc + i32::from(t) + 2) >> 2);
        }
    }

    /// The angular modes, 2 to 34 (8.4.4.2.6). The horizontal ones, 2 to 17, are the vertical
    /// ones with the two sides, and then the block's lines and columns, swapped.
    fn angular<S: Sample>(&self, mode: u8, edge: bool, most: i32, out: &mut [S]) {
        let n = self.n;
        let angle = ANGLE
            .get(usize::from(mode).wrapping_sub(2))
            .copied()
            .unwrap_or(0);
        let vertical = mode >= 18;
        // `ref`, from ref[ −n ] on: the main side from the corner on, and before it the
        // samples of the other side the angle reaches.
        let mut main = [0u16; 32 + 65];
        let mut other = [0u16; 65];
        let (left, corner, top) = self.sides();
        let (before, from) = main.split_at_mut(n);
        for line in [&mut *from, &mut other[..]] {
            if let Some(s) = line.first_mut() {
                *s = corner;
            }
        }
        let up = left.iter().rev();
        if vertical {
            from.iter_mut().skip(1).zip(top).for_each(|(s, &t)| *s = t);
            other.iter_mut().skip(1).zip(up).for_each(|(s, &l)| *s = l);
        } else {
            from.iter_mut().skip(1).zip(up).for_each(|(s, &l)| *s = l);
            other.iter_mut().skip(1).zip(top).for_each(|(s, &t)| *s = t);
        }
        if angle < 0 {
            let inverse = INVERSE_ANGLE
                .get(usize::from(mode).wrapping_sub(11))
                .copied()
                .unwrap_or(0);
            let reached = (-(n as i32 * angle) >> 5) as usize;
            for (i, s) in (1..=reached as i32).zip(before.iter_mut().rev()) {
                let at = (-i * inverse + 128) >> 8;
                *s = other.get(at as usize).copied().unwrap_or(0);
            }
        }
        if vertical {
            along(&main, n, angle, out);
        } else {
            let mut block = [S::default(); 32 * 32];
            along(&main, n, angle, &mut block);
            transpose(&block, n, out);
        }
        if edge && angle == 0 {
            // The first column of mode 26, or line of mode 10, follows the other side's slope.
            let first = main.get(n + 1).map_or(0, |&s| i32::from(s));
            let slope = |s: u16| first + ((i32::from(s) - i32::from(corner)) >> 1);
            let step = if vertical { n } else { 1 };
            for (s, &o) in out
                .iter_mut()
                .step_by(step)
                .zip(other.iter().skip(1))
                .take(n)
            {
                *s = S::new(slope(o).clamp(0, most));
            }
        }
    }
}

/// The lines of an angular mode's block: line `y` reads `refs`, `ref` from ref[ −n ] on, at
/// (`y` + 1) * `angle` thirty-seconds of a sample further than the line's own places.
fn along<S: Sample>(refs: &[u16; 97], n: usize, angle: i32, out: &mut [S]) {
    for (y, line) in (1..).zip(out.chunks_exact_mut(n).take(n)) {
        let (idx, fact) = ((y * angle) >> 5, (y * angle) & 31);
        let from = (n as i32 + 1 + idx) as usize;
        let near = refs.get(from..).unwrap_or_default();
        if fact == 0 {
            for (s, &a) in line.iter_mut().zip(near) {
                *s = S::from_short(a as i16);
            }
            continue;
        }
        let far = near.get(1..).unwrap_or_default();
        for (s, (&a, &b)) in line.iter_mut().zip(near.iter().zip(far)) {
            // Below 2^15 with samples of 10 bits, so 16-bit lanes hold it.
            let sum = (32 - fact) as u16 * a + fact as u16 * b + 16;
            *s = S::from_short((sum >> 5) as i16);
        }
    }
}

/// Swaps the lines and columns of an `n` by `n` block.
fn transpose<S: Sample>(block: &[S], n: usize, out: &mut [S]) {
    for (y, line) in block.chunks_exact(n).take(n).enumerate() {
        for (to, &s) in out.iter_mut().skip(y).step_by(n).zip(line) {
            *to = s;
        }
    }
}

impl SliceDecoder<'_> {
    /// Predicts the block at (`x`, `y`) of component `c`, `1 << log2` of its samples across,
    /// in intra `mode`, from the samples decoded around it.
    pub(crate) fn predict_intra(&mut self, c: usize, x: usize, y: usize, log2: u32, mode: u8) {
        let n = 1usize << log2;
        let depth = self.p.bit_depth;
        let mut around = self.around(c, x, y, n);
        let distance = (i32::from(mode) - 26)
            .abs()
            .min((i32::from(mode) - 10).abs());
        let threshold = match n {
            8 => 7,
            16 => 1,
            _ => 0,
        };
        if c == 0 && mode != 1 && n != 4 && distance > threshold {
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
                let mut block = [Default::default(); 32 * 32];
                around.predict(mode, c == 0 && n < 32, depth, &mut block);
                for (to, from) in lines_mut(d, at, stride, n).zip(block.chunks_exact(n)).take(n) {
                    for (t, &s) in to.iter_mut().zip(from) {
                        *t = s;
                    }
                }
            });
        }
        self.count_intra(mode, n);
    }

    /// The samples around the block of `n` samples at (`x`, `y`) of component `c`, those that
    /// may not be used filled in (8.4.4.2.2).
    fn around(&mut self, c: usize, x: usize, y: usize, n: usize) -> Around {
        let sub = usize::from(c > 0);
        let mut around = Around { line: [0; 129], n };
        let Some(plane) = self.pic.planes.get(c) else {
            return around;
        };
        // Whether the sample at (`sx`, `sy`) of the component is decoded and in the slice and
        // tile.
        let there = |sx: usize, sy: usize| {
            self.available(x << sub, y << sub, (sx << sub) as i32, (sy << sub) as i32)
        };
        // The blocks of `n` around are each one of the quadtree's, so decoded whole or not at
        // all: how many samples there are to use below left, left, above and above right.
        let (left, top) = (x > 0 && there(x - 1, y), y > 0 && there(x, y - 1));
        let corner = x > 0 && y > 0 && there(x - 1, y - 1);
        let below = x > 0 && there(x - 1, y + n);
        let right = y > 0 && there(x + n, y - 1);
        let below = if below {
            n.min(plane.height - y - n)
        } else {
            0
        };
        let right = if right { n.min(plane.width - x - n) } else { 0 };
        let counts = [
            below,
            if left { n } else { 0 },
            usize::from(corner),
            if top { n } else { 0 },
            right,
        ];
        let starts = [n - below, n, 2 * n, 2 * n + 1, 3 * n + 1];
        if left {
            let at = plane.at(x - 1, y);
            of_either!(&plane.samples, d => {
                let column = d.get(at..).unwrap_or_default().iter().step_by(plane.width);
                let to = around.line.iter_mut().take(2 * n).rev();
                for (s, v) in to.zip(column).take(n + below) {
                    *s = v.int() as u16;
                }
            });
        }
        if y > 0 {
            let (above, at) = self.pic.undeblocked(c, y - 1, self.p.ctb_log2 - sub as u32);
            let (from, len) = (x - usize::from(corner), 2 * n + 1);
            let to = around
                .line
                .iter_mut()
                .skip(2 * n + 1 - usize::from(corner))
                .take(len);
            of_either!(above, d => {
                let line = d.get(at + from..at + plane.width).unwrap_or_default();
                for (s, v) in to.zip(line) {
                    *s = v.int() as u16;
                }
            });
        }
        let whole = counts.iter().sum::<usize>() == 4 * n + 1;
        if whole && !self.pps.constrained_intra_pred {
            return around;
        }
        let mut available = [false; 129];
        for (start, count) in starts.into_iter().zip(counts) {
            available
                .iter_mut()
                .skip(start)
                .take(count)
                .for_each(|a| *a = true);
        }
        if self.pps.constrained_intra_pred {
            self.hide_inter(&mut available, [x, y], sub, n);
        }
        around.substitute(&available, self.p.bit_depth);
        around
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
