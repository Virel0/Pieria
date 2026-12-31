//! Small copies of a reference frame's luma plane, each sample the mean of a square of 4 × 4
//! or 8 × 8, for the motion search to begin on: a superblock's vector is searched for among
//! every place in a range on the smaller one, and that of each quarter of it around the
//! result on the larger. The means leave out the fine texture that a search on every fourth
//! sample takes for a match where there is none, and 64 samples of a superblock are measured
//! at a place for its 4096.

use crate::frame::Mv;
use crate::plane::Plane;

/// A plane of means, 8 bits each.
#[derive(Debug, Clone, Default)]
struct Small {
    width: usize,
    height: usize,
    samples: Vec<u8>,
}

/// A reference frame's luma plane at a quarter and at an eighth of its size.
#[derive(Debug, Clone, Default)]
pub(crate) struct Coarse {
    quarter: Small,
    eighth: Small,
}

/// A block of means to look for, at most 16 × 16, by rows.
pub(crate) type Means = Vec<u8>;

impl Small {
    /// The sum of absolute differences between `block`, `n` × `n`, and the samples at `x`,
    /// `y`, which must hold it.
    fn sad(&self, block: &[u8], n: usize, x: usize, y: usize) -> u32 {
        let mut total = 0u32;
        for (i, row) in block.chunks(n).enumerate() {
            let from = (y + i) * self.width + x;
            let against = self.samples.get(from..from + n).unwrap_or(&[]);
            let line: u32 = row
                .iter()
                .zip(against)
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            total += line;
        }
        total
    }

    /// The place within `range` samples of `centre` where `block`, `n` × `n` and lying at
    /// `at`, has the least sum of absolute differences, as a vector from `at`; places past
    /// the plane are left out, and of equal sums the vector nearest `centre` wins.
    fn search(
        &self,
        block: &[u8],
        n: usize,
        at: (usize, usize),
        centre: (i32, i32),
        range: i32,
    ) -> (i32, i32) {
        let most = |size: usize| size.saturating_sub(n) as i32;
        let (max_x, max_y) = (most(self.width), most(self.height));
        let (ax, ay) = (at.0 as i32, at.1 as i32);
        let mut best = ((0, 0), u32::MAX);
        for dy in centre.1 - range..=centre.1 + range {
            let y = ay + dy;
            if y < 0 || y > max_y {
                continue;
            }
            for dx in centre.0 - range..=centre.0 + range {
                let x = ax + dx;
                if x < 0 || x > max_x {
                    continue;
                }
                let far = ((dx - centre.0).abs() + (dy - centre.1).abs()) as u32;
                let cost = self.sad(block, n, x as usize, y as usize) * 4 + far;
                if cost < best.1 {
                    best = ((dx, dy), cost);
                }
            }
        }
        best.0
    }
}

/// The means of squares of `step` × `step` samples of the `size` × `size` block of `plane`
/// at `x`, `y`, scaled to 8 bits from `bit_depth`.
pub(crate) fn means(
    plane: &Plane,
    (x, y, size): (usize, usize, usize),
    step: usize,
    bit_depth: u8,
) -> Means {
    let n = size / step;
    let shift = (step * step).ilog2() + u32::from(bit_depth.saturating_sub(8));
    let mut sums = vec![0u32; n * n];
    for i in 0..size {
        let row = plane.row(x, y + i, size);
        let into = sums.chunks_mut(n).nth(i / step).unwrap_or(&mut []);
        for (sum, part) in into.iter_mut().zip(row.chunks(step)) {
            *sum += part.iter().map(|&s| u32::from(s)).sum::<u32>();
        }
    }
    sums.into_iter()
        .map(|s| (s >> shift).min(255) as u8)
        .collect()
}

impl Coarse {
    /// The small copies of `plane`, a frame's luma at `bit_depth` extended to whole
    /// superblocks.
    pub(crate) fn of(plane: &Plane, bit_depth: u8) -> Self {
        let (width, height) = (plane.width() / 4, plane.rows() / 4);
        let shift = 4 + u32::from(bit_depth.saturating_sub(8));
        let mut quarter = Small {
            width,
            height,
            samples: Vec::with_capacity(width * height),
        };
        let mut sums = vec![0u32; width];
        for y in 0..height {
            sums.fill(0);
            for i in 0..4 {
                let row = plane.row(0, y * 4 + i, width * 4);
                for (sum, part) in sums.iter_mut().zip(row.chunks(4)) {
                    *sum += part.iter().map(|&s| u32::from(s)).sum::<u32>();
                }
            }
            let means = sums.iter().map(|&s| (s >> shift).min(255) as u8);
            quarter.samples.extend(means);
        }
        let (w8, h8) = (width / 2, height / 2);
        let mut eighth = Small {
            width: w8,
            height: h8,
            samples: Vec::with_capacity(w8 * h8),
        };
        for y in 0..h8 {
            let rows = quarter
                .samples
                .get(2 * y * width..(2 * y + 2) * width)
                .unwrap_or(&[]);
            let (top, bottom) = rows.split_at(rows.len() / 2);
            for (a, b) in top.chunks(2).zip(bottom.chunks(2)) {
                let sum: u32 = a.iter().chain(b).map(|&s| u32::from(s)).sum();
                eighth.samples.push((sum / 4) as u8);
            }
        }
        Self { quarter, eighth }
    }

    /// A vector for the superblock of `source` at `x`, `y`: where its means lie in the
    /// smaller copy, at most `reach` of that copy's samples (8 of the frame's each) from
    /// where it is.
    pub(crate) fn superblock(
        &self,
        source: &Plane,
        (x, y): (usize, usize),
        bit_depth: u8,
        reach: i32,
    ) -> Mv {
        let block = means(source, (x, y, 64), 8, bit_depth);
        let (dx, dy) = self.eighth.search(&block, 8, (x / 8, y / 8), (0, 0), reach);
        [dy * 64, dx * 64]
    }

    /// A vector for each quarter of the superblock of `source` at `x`, `y`: the best of
    /// `starts` for it by its means in the larger copy, and around that by 2 of its samples
    /// (8 of the frame's).
    pub(crate) fn quarters(
        &self,
        source: &Plane,
        (x, y): (usize, usize),
        bit_depth: u8,
        starts: &[Mv],
    ) -> [Mv; 4] {
        let block = means(source, (x, y, 64), 4, bit_depth);
        let mut out = [[0, 0]; 4];
        for (k, mv) in out.iter_mut().enumerate() {
            let (ox, oy) = ((k % 2) * 8, (k / 2) * 8);
            let mut part = Vec::with_capacity(64);
            for row in block.chunks(16).skip(oy).take(8) {
                part.extend_from_slice(row.get(ox..ox + 8).unwrap_or(&[]));
            }
            let at = (x / 4 + ox, y / 4 + oy);
            let mut best = ((0, 0), u32::MAX);
            for start in starts {
                let centre = (start[1] >> 5, start[0] >> 5);
                let found = self.quarter.search(&part, 8, at, centre, 0);
                let (px, py) = (at.0 as i32 + found.0, at.1 as i32 + found.1);
                if (found != (0, 0) || centre == (0, 0)) && px >= 0 && py >= 0 {
                    let sad = self.quarter.sad(&part, 8, px as usize, py as usize);
                    if sad < best.1 {
                        best = (centre, sad);
                    }
                }
            }
            let (dx, dy) = self.quarter.search(&part, 8, at, best.0, 2);
            *mv = [dy * 32, dx * 32];
        }
        out
    }
}
