//! Intra prediction (ITU-T H.265, 8.4.4.2): a block from the samples to its left and above.

use crate::simd;
use crate::tables::{ANGLES, INVERSE_ANGLES};

/// The planar mode.
pub(crate) const PLANAR: u8 = 0;
/// The mode of one value.
pub(crate) const DC: u8 = 1;
/// The mode that repeats the samples to the left.
pub(crate) const HORIZONTAL: u8 = 10;
/// The mode that repeats the samples above.
pub(crate) const VERTICAL: u8 = 26;

/// The most samples to one side of a block: twice 32.
const SIDE: usize = 64;

/// The samples around a block `n` across: [`Edge::CORNER`] is the one above and to the left,
/// those before it go down the left side from there, and those after it along the top.
#[derive(Debug, Clone)]
pub(crate) struct Edge {
    /// The samples.
    pub(crate) line: [u16; 2 * SIDE + 1],
    /// The block's size.
    pub(crate) n: usize,
}

impl Edge {
    /// Where the corner is.
    pub(crate) const CORNER: usize = SIDE;

    /// An edge of nothing, for a block `n` across.
    pub(crate) fn new(n: usize) -> Self {
        Self {
            line: [0; 2 * SIDE + 1],
            n,
        }
    }

    /// The sample `k` down the left side, from 0.
    #[inline(always)]
    fn left(&self, k: usize) -> i32 {
        i32::from(self.line.get(SIDE - 1 - k).copied().unwrap_or(0))
    }

    /// The sample `k` along the top, from 0.
    #[inline(always)]
    fn top(&self, k: usize) -> i32 {
        i32::from(self.line.get(SIDE + 1 + k).copied().unwrap_or(0))
    }

    /// Fills in the samples that aren't there (8.4.4.2.2): `there` says so for each place of
    /// `line`. Each takes the nearest one before it going from the bottom left up and then to
    /// the right, the first ones the first that is there, and all the middle value of `depth`
    /// bits if none is.
    pub(crate) fn substitute(&mut self, there: &[bool; 2 * SIDE + 1], depth: u32) {
        let span = SIDE - 2 * self.n..=SIDE + 2 * self.n;
        let known = |i: &usize| there.get(*i) == Some(&true);
        let Some(first) = span.clone().find(known) else {
            self.line = [1 << (depth - 1); 2 * SIDE + 1];
            return;
        };
        let mut last = self.line.get(first).copied().unwrap_or(0);
        for i in span {
            match (self.line.get_mut(i), known(&i)) {
                (Some(v), true) => last = *v,
                (Some(v), false) => *v = last,
                (None, _) => {}
            }
        }
    }

    /// Whether 8.4.4.2.3 filters the samples around a luma block `n` across for `mode`.
    pub(crate) fn smooths(n: usize, mode: u8) -> bool {
        let far = (i32::from(mode) - 26)
            .abs()
            .min((i32::from(mode) - 10).abs());
        let least = match n {
            8 => 7,
            16 => 1,
            32 => 0,
            _ => return false,
        };
        mode != DC && far > least
    }

    /// The samples filtered as 8.4.4.2.3 has luma's of `depth` bits where it filters them:
    /// blocks of 32 strongly where both sides are flat.
    pub(crate) fn smoothed(&self, depth: u32) -> Self {
        let n = self.n;
        let mut out = self.clone();
        let (corner, down, right) = (self.at(SIDE), self.left(2 * n - 1), self.top(2 * n - 1));
        let flat = |end: i32, middle: i32| (corner + end - 2 * middle).abs() < 1 << (depth - 5);
        if n == 32 && flat(down, self.left(n - 1)) && flat(right, self.top(n - 1)) {
            for k in 0..63 {
                let (k32, weight) = (k as i32, 63 - k as i32);
                if let Some(v) = out.line.get_mut(SIDE - 1 - k) {
                    *v = ((weight * corner + (k32 + 1) * down + 32) >> 6) as u16;
                }
                if let Some(v) = out.line.get_mut(SIDE + 1 + k) {
                    *v = ((weight * corner + (k32 + 1) * right + 32) >> 6) as u16;
                }
            }
            return out;
        }
        let from = self
            .line
            .get(SIDE - 2 * n..=SIDE + 2 * n)
            .unwrap_or_default();
        let to = out
            .line
            .get_mut(SIDE - 2 * n + 1..SIDE + 2 * n)
            .unwrap_or_default();
        for (v, three) in to.iter_mut().zip(from.windows(3)) {
            if let [a, b, c] = *three {
                *v = ((u32::from(a) + 2 * u32::from(b) + u32::from(c) + 2) >> 2) as u16;
            }
        }
        out
    }

    /// The sample at place `i` of the line.
    #[inline(always)]
    fn at(&self, i: usize) -> i32 {
        i32::from(self.line.get(i).copied().unwrap_or(0))
    }

    /// Predicts a block in `mode` into `out`, `n` samples a line; `luma` of `depth` bits has
    /// its first line and column smoothed in some modes, if it is under 32 across.
    pub(crate) fn predict(&self, mode: u8, (luma, depth): (bool, u32), out: &mut [u16]) {
        let smooth = luma && self.n < 32;
        match mode {
            PLANAR => self.planar(out),
            DC => self.dc(smooth, out),
            _ => self.angular(mode, smooth.then_some(depth), out),
        }
    }

    fn planar(&self, out: &mut [u16]) {
        let n = self.n;
        let shift = n.ilog2() + 1;
        let (right, below) = (self.top(n), self.left(n));
        for (y, line) in out.chunks_exact_mut(n).take(n).enumerate() {
            let left = self.left(y);
            let (down, up) = ((y + 1) as i32 * below, (n - 1 - y) as i32);
            for (x, v) in line.iter_mut().enumerate() {
                let across = (n - 1 - x) as i32 * left + (x + 1) as i32 * right;
                *v = ((across + up * self.top(x) + down + n as i32) >> shift) as u16;
            }
        }
    }

    fn dc(&self, smooth: bool, out: &mut [u16]) {
        let n = self.n;
        let sum: i32 = (0..n).map(|k| self.left(k) + self.top(k)).sum();
        let dc = (sum + n as i32) >> (n.ilog2() + 1);
        for v in out.iter_mut().take(n * n) {
            *v = dc as u16;
        }
        if !smooth {
            return;
        }
        for (y, line) in out.chunks_exact_mut(n).take(n).enumerate() {
            if y == 0 {
                for (x, v) in line.iter_mut().enumerate().skip(1) {
                    *v = ((self.top(x) + 3 * dc + 2) >> 2) as u16;
                }
            }
            if let Some(v) = line.first_mut() {
                *v = if y == 0 {
                    (self.left(0) + 2 * dc + self.top(0) + 2) >> 2
                } else {
                    (self.left(y) + 3 * dc + 2) >> 2
                } as u16;
            }
        }
    }

    /// The angular modes (8.4.4.2.6): `smooth` holds the bit depth if the pure vertical and
    /// horizontal modes' first column or line follows the other side.
    fn angular(&self, mode: u8, smooth: Option<u32>, out: &mut [u16]) {
        let n = self.n;
        let down = mode >= 18;
        let angle = i32::from(ANGLES.get(usize::from(mode) - 2).copied().unwrap_or(0));
        // The side the mode goes along, and the other one, both from the corner on.
        let along = |k: usize| {
            if down {
                self.at(SIDE + k)
            } else {
                self.at(SIDE - k)
            }
        };
        let other = |k: usize| {
            if down {
                self.at(SIDE - k)
            } else {
                self.at(SIDE + k)
            }
        };
        // `ref`, with room for 32 samples before its first.
        let mut reference = [0u16; 32 + 2 * 32 + 1];
        let side = if down {
            SIDE..=SIDE + 2 * n
        } else {
            SIDE - 2 * n..=SIDE
        };
        let side = self.line.get(side).unwrap_or_default();
        let to = reference.get_mut(32..).unwrap_or_default().iter_mut();
        if down {
            to.zip(side).for_each(|(v, &s)| *v = s);
        } else {
            to.zip(side.iter().rev()).for_each(|(v, &s)| *v = s);
        }
        let last = (n as i32 * angle) >> 5;
        if angle < 0 && last < -1 {
            let inverse = INVERSE_ANGLES
                .get(usize::from(mode) - 11)
                .copied()
                .unwrap_or(0);
            for x in last..0 {
                let from = (x * i32::from(inverse) + 128) >> 8;
                if let Some(v) = reference.get_mut((32 + x) as usize) {
                    *v = other(from as usize) as u16;
                }
            }
        }
        match n {
            4 => along_lines::<4>(&reference, angle, out),
            8 => along_lines::<8>(&reference, angle, out),
            16 => along_lines::<16>(&reference, angle, out),
            _ => along_lines::<32>(&reference, angle, out),
        }
        if !down {
            simd::turn(simd::level(), n, out);
        }
        let Some(depth) = smooth.filter(|_| angle == 0) else {
            return;
        };
        let most = (1 << depth) - 1;
        for k in 0..n {
            let value = (along(1) + ((other(k + 1) - along(0)) >> 1)).clamp(0, most);
            let place = if down { k * n } else { k };
            if let Some(v) = out.get_mut(place) {
                *v = value as u16;
            }
        }
    }
}

/// The mode chroma is predicted in (8.4.3), for luma's mode and `intra_chroma_pred_mode`.
pub(crate) fn chroma_mode(luma: u8, choice: u8) -> u8 {
    let mode = match choice {
        0 => PLANAR,
        1 => VERTICAL,
        2 => HORIZONTAL,
        3 => DC,
        _ => return luma,
    };
    if mode == luma { 34 } else { mode }
}

/// The three likeliest modes of a block (8.4.2), from those of the blocks to its left and
/// above, [`DC`] standing for one that isn't there, isn't intra coded or is in the coding tree
/// block above.
pub(crate) fn likely(left: u8, above: u8) -> [u8; 3] {
    if left != above {
        let third = if left != PLANAR && above != PLANAR {
            PLANAR
        } else if left != DC && above != DC {
            DC
        } else {
            VERTICAL
        };
        [left, above, third]
    } else if left < 2 {
        [PLANAR, DC, VERTICAL]
    } else {
        [left, 2 + (left + 29) % 32, 2 + (left - 1) % 32]
    }
}

/// The block `N` across that the modes that go down by `angle` make of `reference`, whose first
/// sample is the 33rd; the other modes' columns, turned into lines after.
#[inline]
fn along_lines<const N: usize>(reference: &[u16], angle: i32, out: &mut [u16]) {
    for (a, line) in out.as_chunks_mut::<N>().0.iter_mut().take(N).enumerate() {
        let along = (a as i32 + 1) * angle;
        let part = (along & 31) as u16;
        let first = (33 + (along >> 5)) as usize;
        let from = |first: usize| reference.get(first..).and_then(<[u16]>::first_chunk::<N>);
        let Some(near) = from(first) else {
            return;
        };
        if part == 0 {
            *line = *near;
        } else if let Some(next) = from(first + 1) {
            // Within 16 bits, for samples of up to 11.
            for ((v, &near), &next) in line.iter_mut().zip(near).zip(next) {
                *v = ((32 - part) * near + part * next + 16) >> 5;
            }
        }
    }
}

#[cfg(test)]
mod tests;
