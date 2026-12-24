//! Intra sample prediction (ITU-T H.265, 8.4.4.2): the neighbouring samples gathered,
//! substituted where they may not be used and smoothed, then the planar, DC and angular
//! predictors, written in the block's place.

use crate::picture::Cell;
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
    /// p[−1][y], for y from −1.
    #[inline]
    fn left(&self, y: isize) -> i32 {
        self.at(2 * self.n as isize - 1 - y)
    }

    /// p[x][−1], for x from −1.
    #[inline]
    fn top(&self, x: isize) -> i32 {
        self.at(2 * self.n as isize + 1 + x)
    }

    #[inline]
    fn at(&self, i: isize) -> i32 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.line.get(i))
            .map_or(0, |&v| i32::from(v))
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
        let (corner, end_left, end_top) =
            (self.at(2 * n as isize), self.at(0), self.at(4 * n as isize));
        let flat = |end: i32, middle: i32| (corner + end - 2 * middle).abs() < 1 << (bit_depth - 5);
        if strong
            && flat(end_top, self.top(n as isize - 1))
            && flat(end_left, self.left(n as isize - 1))
        {
            for i in 0..63 {
                let ramp = |end: i32| (((63 - i) * corner + (i + 1) * end + 32) >> 6) as u16;
                let (l, t) = (2 * n - 1 - i as usize, 2 * n + 1 + i as usize);
                if let Some(s) = self.line.get_mut(l) {
                    *s = ramp(end_left);
                }
                if let Some(s) = self.line.get_mut(t) {
                    *s = ramp(end_top);
                }
            }
            return true;
        }
        let mut before = end_left;
        for i in 1..4 * n {
            let here = self.at(i as isize);
            let after = self.at(i as isize + 1);
            if let Some(s) = self.line.get_mut(i) {
                *s = ((before + 2 * here + after + 2) >> 2) as u16;
            }
            before = here;
        }
        false
    }

    /// The block predicted in `mode` (8.4.4.2.4 to 8.4.4.2.6), a line after another in `out`;
    /// `edge` says whether the DC, horizontal and vertical modes filter their first line and
    /// column (luma blocks under 32 samples).
    pub(crate) fn predict(&self, mode: u8, edge: bool, bit_depth: u32, out: &mut [u16]) {
        let n = self.n;
        let most = (1i32 << bit_depth) - 1;
        let mut put = |x: usize, y: usize, v: i32| {
            if let Some(s) = out.get_mut(y * n + x) {
                *s = v as u16;
            }
        };
        match mode {
            0 => {
                let shift = n.trailing_zeros() + 1;
                let (right, bottom) = (self.top(n as isize), self.left(n as isize));
                for y in 0..n {
                    for x in 0..n {
                        let (xi, yi, ni) = (x as i32, y as i32, n as i32);
                        let v = (ni - 1 - xi) * self.left(y as isize)
                            + (xi + 1) * right
                            + (ni - 1 - yi) * self.top(x as isize)
                            + (yi + 1) * bottom
                            + ni;
                        put(x, y, v >> shift);
                    }
                }
            }
            1 => {
                let sum: i32 = (0..n as isize).map(|i| self.top(i) + self.left(i)).sum();
                let dc = (sum + n as i32) >> (n.trailing_zeros() + 1);
                for y in 0..n {
                    for x in 0..n {
                        put(x, y, dc);
                    }
                }
                if edge {
                    put(0, 0, (self.left(0) + 2 * dc + self.top(0) + 2) >> 2);
                    for i in 1..n {
                        put(i, 0, (self.top(i as isize) + 3 * dc + 2) >> 2);
                        put(0, i, (self.left(i as isize) + 3 * dc + 2) >> 2);
                    }
                }
            }
            _ => self.angular(mode, edge, most, &mut put),
        }
    }

    /// The angular modes, 2 to 34 (8.4.4.2.6).
    fn angular(&self, mode: u8, edge: bool, most: i32, put: &mut impl FnMut(usize, usize, i32)) {
        let n = self.n as isize;
        let angle = ANGLE
            .get(usize::from(mode).wrapping_sub(2))
            .copied()
            .unwrap_or(0);
        let vertical = mode >= 18;
        // The main side read along, and the other, which lends samples before its start.
        let main = |i: isize| if vertical { self.top(i) } else { self.left(i) };
        let side = |i: isize| if vertical { self.left(i) } else { self.top(i) };
        let inverse = INVERSE_ANGLE
            .get(usize::from(mode).wrapping_sub(11))
            .copied()
            .unwrap_or(0) as isize;
        let reference = |i: isize| {
            if i >= 0 {
                main(i - 1)
            } else {
                side(-1 + ((i * inverse + 128) >> 8))
            }
        };
        for along in 0..n {
            let step = (along + 1) * angle as isize;
            let (idx, fact) = (step >> 5, (step & 31) as i32);
            for across in 0..n {
                let a = reference(across + idx + 1);
                let v = if fact == 0 {
                    a
                } else {
                    ((32 - fact) * a + fact * reference(across + idx + 2) + 16) >> 5
                };
                let (x, y) = if vertical {
                    (across, along)
                } else {
                    (along, across)
                };
                put(x as usize, y as usize, v);
            }
        }
        if edge && angle == 0 {
            let corner = self.top(-1);
            for i in 0..n {
                let v = (main(0) + ((side(i) - corner) >> 1)).clamp(0, most);
                let (x, y) = if vertical { (0, i) } else { (i, 0) };
                put(x as usize, y as usize, v);
            }
        }
    }
}

impl SliceDecoder<'_> {
    /// Predicts the block at (`x`, `y`) of component `c`, `1 << log2` of its samples across,
    /// in intra `mode`, from the samples decoded around it.
    pub(crate) fn predict_intra(&mut self, c: usize, x: usize, y: usize, log2: u32, mode: u8) {
        let n = 1usize << log2;
        let sub = usize::from(c > 0);
        let mut around = Around { line: [0; 129], n };
        let mut available = [false; 129];
        // A neighbouring sample at (`sx`, `sy`) of the component, if it may be used.
        let constrained = self.pps.constrained_intra_pred;
        let mut hidden = false;
        let Some(plane) = self.pic.planes.get(c) else {
            return;
        };
        let unit = 4 >> sub;
        let mut gather = |start: usize, len: usize, sx: isize, sy: isize, dx: isize, dy: isize| {
            let (xl, yl) = ((sx << sub) as i32, (sy << sub) as i32);
            let mut ok = self.available(x << sub, y << sub, xl, yl);
            if ok && constrained && !self.pic.cell(xl as usize, yl as usize).has(Cell::INTRA) {
                ok = false;
                hidden = true;
            }
            if !ok {
                return;
            }
            for i in 0..len {
                let (px, py) = (sx + dx * i as isize, sy + dy * i as isize);
                if let (Some(s), Some(a)) =
                    (around.line.get_mut(start + i), available.get_mut(start + i))
                {
                    *s = plane.get(px as usize, py as usize);
                    *a = true;
                }
            }
        };
        let (xi, yi) = (x as isize, y as isize);
        // Up the left side in units of 4 luma samples, the corner, then along the top.
        for u in 0..2 * n / unit {
            let bottom = yi + (2 * n - 1 - u * unit) as isize;
            gather(u * unit, unit, xi - 1, bottom, 0, -1);
            gather(
                2 * n + 1 + u * unit,
                unit,
                xi + (u * unit) as isize,
                yi - 1,
                1,
                0,
            );
        }
        gather(2 * n, 1, xi - 1, yi - 1, 0, 0);
        if hidden {
            self.tools.hit(Tool::ConstrainedIntra);
        }
        let depth = self.p.bit_depth;
        around.substitute(&available, depth);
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
        let mut block = [0u16; 32 * 32];
        around.predict(mode, c == 0 && n < 32, depth, &mut block);
        if let Some(plane) = self.pic.planes.get_mut(c) {
            for (line, row) in block.chunks_exact(n).take(n).enumerate() {
                plane.row_mut(x, y + line, n).copy_from_slice(row);
            }
        }
        self.count_intra(mode, n);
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
