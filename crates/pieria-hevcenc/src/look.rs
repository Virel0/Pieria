//! A look at each picture as it comes, at half its size and 8 bits: what it costs to predict
//! from itself and from the picture before, for the rate control, and whether it starts a new
//! scene.
//!
//! The costs are the ones `pieria-h264enc`'s look ahead gives its rate control, which this
//! encoder shares: for each 16x16 samples, 64 times `log2(1 + left / D)` of the squares a
//! prediction leaves at half size, by the rate of Gaussian noise at a distortion (Shannon
//! 1948). That encoder's look ahead reads its pictures a macroblock at a time through its own
//! vector code, so this one is separate for now (`docs/decisions/hevc-cpu-encoder.md`).

use std::sync::Arc;

use crate::params::Shape;
use crate::pixels::Lines;
use crate::plane::Source;
use crate::sample::Sample;
use crate::simd;
use crate::tone::{Spread, faded, spread};

/// Blocks at half size are 8 samples across: 16 of the picture's.
const BLOCK: usize = 8;

/// The binary logarithms of the distortions costs are counted at: for the bits at a middle
/// quantiser and at the coarsest.
const MIDDLE: u32 = 12;
const COARSE: u32 = 18;

/// What a block leaves that the picture before predicts no better than its own samples do.
pub(crate) const NOTHING: u32 = u32::MAX;

/// The binary logarithm of the squares over 8x8 samples, their mean taken off, that count as no
/// detail: near the constant SSIM has for them.
const FLAT: u32 = 11;

/// How far a block is looked for in the picture before, in samples at half size.
const REACH: isize = 12;

/// What a block costs whose prediction leaves squares adding up to `left`: 64 times
/// `log2(1 + left / 2^even)`, straight between whole logarithms.
pub(crate) fn rate(left: u32, even: u32) -> u64 {
    let x = left.saturating_add(1 << even);
    let whole = x.ilog2();
    u64::from(64 * (whole - even) + ((x - (1 << whole)) >> (whole - 6)))
}

/// A picture's luma at half its size, 8 bits a sample.
#[derive(Debug)]
pub(crate) struct Half {
    samples: Vec<u8>,
    wide: usize,
    high: usize,
    /// What it cost to predict from itself, and from the picture before it.
    costs: [u64; 2],
    /// The mean and the deviation of its samples.
    pub(crate) spread: Spread,
    /// Each whole block's samples added up, line by line.
    pub(crate) means: Vec<u16>,
}

impl Half {
    fn new<T: Sample>(source: &Source<T>, depth: u32) -> Self {
        let Some(luma) = source.planes.first() else {
            return Self {
                samples: Vec::new(),
                wide: 0,
                high: 0,
                costs: [0; 2],
                spread: [0.0; 2],
                means: Vec::new(),
            };
        };
        let (wide, high) = (luma.stride / 2, luma.data.len() / luma.stride.max(1) / 2);
        let mut samples = Vec::with_capacity(wide * high);
        let shift = depth - 8 + 2;
        for pair in luma.data.chunks_exact(2 * luma.stride).take(high) {
            let (first, second) = pair.split_at(luma.stride);
            let fours = first
                .as_chunks::<2>()
                .0
                .iter()
                .zip(second.as_chunks::<2>().0);
            samples.extend(fours.take(wide).map(|(a, b)| {
                let sum: u32 = a.iter().chain(b).map(|&v| Into::<u32>::into(v)).sum();
                ((sum + (1 << (shift - 1))) >> shift) as u8
            }));
        }
        Self {
            samples,
            wide,
            high,
            costs: [0; 2],
            spread: [0.0; 2],
            means: Vec::new(),
        }
    }

    /// Notes what a fade is found by, [`Half::spread`] and [`Half::means`], of whole blocks.
    fn measure(&mut self) {
        let across = self.wide / BLOCK;
        let (mut sum, mut squares) = (0u64, 0u64);
        for lines in self.samples.chunks_exact((self.wide * BLOCK).max(1)) {
            let mut means = vec![0u16; across];
            for line in lines.chunks_exact(self.wide) {
                for (mean, eight) in means.iter_mut().zip(line.as_chunks::<BLOCK>().0) {
                    *mean += eight.iter().map(|&v| u16::from(v)).sum::<u16>();
                    let of = eight.iter().map(|&v| u32::from(v) * u32::from(v));
                    squares += u64::from(of.sum::<u32>());
                }
            }
            sum += means.iter().map(|&v| u64::from(v)).sum::<u64>();
            self.means.extend(means);
        }
        self.spread = spread(sum, squares, self.means.len() * BLOCK * BLOCK);
    }

    /// The picture's samples at other contrast and brightness, times `by` plus `add`.
    fn faded(&self, [by, add]: [f64; 2]) -> Self {
        let table: [u8; 256] = std::array::from_fn(|v| {
            let v = v as f64 * by + add;
            (v + 0.5).clamp(0.0, 255.0) as u8
        });
        let of = |&v: &u8| table.get(usize::from(v)).copied().unwrap_or(v);
        Self {
            samples: self.samples.iter().map(of).collect(),
            means: Vec::new(),
            ..*self
        }
    }

    /// The block at (`x`, `y`), if it lies within the picture.
    fn place(&self, x: isize, y: isize) -> Option<Lines<'_, u8>> {
        let inside = x >= 0 && y >= 0;
        let (x, y) = (x as usize, y as usize);
        if !inside || x + BLOCK > self.wide || y + BLOCK > self.high {
            return None;
        }
        Some(Lines::from(&self.samples, self.wide, [x, y]))
    }

    /// The lines of the block at (`x`, `y`), if it lies within the picture.
    fn block(&self, x: isize, y: isize) -> Option<impl Iterator<Item = &[u8]>> {
        self.place(x, y).map(lines)
    }
}

/// The lines of a block.
fn lines(block: Lines<'_, u8>) -> impl Iterator<Item = &[u8]> {
    let lines = block.iter().take(BLOCK);
    lines.map(|line| line.get(..BLOCK).unwrap_or_default())
}

/// The squares of the differences of two blocks.
fn squares<'a>(a: impl Iterator<Item = &'a [u8]>, b: impl Iterator<Item = &'a [u8]>) -> u32 {
    let mut sum = 0;
    for (a, b) in a.zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            let d = u32::from(a.abs_diff(b));
            sum += d * d;
        }
    }
    sum
}

/// What a picture costs to predict, as the rate control takes it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Costs {
    /// From itself and from the picture before, at the middle quantiser.
    pub(crate) middle: [u64; 2],
    /// The same at the coarsest.
    pub(crate) coarse: [u64; 2],
}

/// A picture looked at.
#[derive(Debug, Clone)]
pub(crate) struct Look {
    /// The picture at half size, for the next one to be compared with.
    pub(crate) half: Arc<Half>,
    /// Its costs, as of all its blocks of 16x16.
    pub(crate) costs: Costs,
    /// Whether it starts a new scene: little of it is predicted from the picture before.
    pub(crate) new: bool,
    /// Each whole block of 16x16, line by line.
    parts: Vec<Part>,
    /// How many of them a line has.
    across: usize,
    /// The mean of their detail.
    usual: i32,
}

/// A block of 16x16 samples looked at.
#[derive(Debug, Clone, Copy)]
struct Part {
    /// What it costs to predict from itself.
    own: u64,
    /// What predicting it from the picture before leaves of that.
    left: u64,
    /// The squares that leaves at half size, or [`NOTHING`].
    squares: u32,
    /// How much detail it has: the mean of the logarithms of its four 8x8 blocks' variances,
    /// in 64ths.
    detail: i32,
    /// Where in that picture it is predicted from, in half samples at half size from its place.
    moved: [i16; 2],
}

impl Look {
    /// How many blocks of 16x16 across and down were looked at.
    pub(crate) fn size(&self) -> (usize, usize) {
        let across = self.across.max(1);
        (across, self.parts.len() / across)
    }

    /// Where in the picture before block `at` is predicted from, in half samples at half
    /// size from its place, and the squares that leaves, or [`NOTHING`].
    pub(crate) fn moved(&self, at: usize) -> ([i16; 2], u32) {
        let part = self.parts.get(at);
        part.map_or(([0; 2], NOTHING), |part| (part.moved, part.squares))
    }

    /// How many 64ths of a doubling more variance block `at` has than the picture's others.
    pub(crate) fn detail(&self, at: usize) -> i32 {
        self.parts
            .get(at)
            .map_or(0, |part| part.detail - self.usual)
    }

    /// How many blocks of 16x16 were looked at.
    pub(crate) fn blocks(&self) -> usize {
        self.parts.len()
    }

    /// What the coding tree blocks of each row of a picture of `shape` cost together up to each
    /// of them, from none to all, predicted from the picture itself alone if it is a `key` one.
    /// Each has a quarter of their mean on top, as none is free.
    pub(crate) fn shares(&self, shape: &Shape, key: bool) -> Vec<Vec<u64>> {
        let (columns, rows) = (shape.columns(), shape.rows());
        let mut sums = vec![vec![0; columns + 1]; rows];
        let mut all = 0;
        for (y, line) in self.parts.chunks(self.across.max(1)).enumerate() {
            for (x, part) in line.iter().enumerate() {
                let cost = if key { part.own } else { part.left };
                all += cost;
                let row = sums.get_mut(y / 4);
                if let Some(sum) = row.and_then(|row| row.get_mut(x / 4 + 1)) {
                    *sum += cost;
                }
            }
        }
        let each = (all / (4 * columns * rows).max(1) as u64).max(1);
        for row in &mut sums {
            let mut sum = 0;
            for cost in row.iter_mut().skip(1) {
                sum += *cost + each;
                *cost = sum;
            }
        }
        sums
    }

    /// Looks at `source`, of samples of `depth` bits, which follows `before`: `thorough`ly, so
    /// that fades are seen for what they are and vectors have half samples.
    pub(crate) fn new<T: Sample>(
        source: &Source<T>,
        depth: u32,
        before: Option<&Half>,
        thorough: bool,
    ) -> Self {
        let mut half = Half::new(source, depth);
        if thorough {
            half.measure();
        }
        // In a fade, the picture before as it would be at this one's brightness.
        let toned = before
            .filter(|_| thorough)
            .and_then(|b| faded(b, &half).map(|by| b.faded(by)));
        let before = toned.as_ref().or(before);
        let mut costs = Costs::default();
        let (mut blocks, mut still) = (0u64, [0i16; 2]);
        let mut parts = Vec::new();
        let across = half.wide / BLOCK;
        for y in (0..half.high.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
            for x in (0..half.wide.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
                let (x, y) = (x as isize, y as isize);
                let intra = half.within(x, y);
                let (inter, moved) = match before {
                    Some(before) => half.from(before, [x, y], still),
                    None => (u32::MAX, [0; 2]),
                };
                still = moved;
                let (inter, moved) = match before {
                    Some(before) if thorough => half.finer(before, [x, y], (inter, moved)),
                    _ => (inter, moved.map(|v| 2 * v)),
                };
                let squares = if inter <= intra { inter } else { NOTHING };
                let inter = inter.min(intra);
                parts.push(Part {
                    own: rate(intra, MIDDLE),
                    left: rate(inter, MIDDLE),
                    squares,
                    detail: detail(source, [2 * x as usize, 2 * y as usize], depth),
                    moved,
                });
                costs.middle[0] += rate(intra, MIDDLE);
                costs.middle[1] += rate(inter, MIDDLE);
                costs.coarse[0] += rate(intra, COARSE);
                costs.coarse[1] += rate(inter, COARSE);
                blocks += 1;
            }
        }
        // As of every 16x16 samples of the picture, the ones at its edges too.
        let all = (half.wide.div_ceil(BLOCK) * half.high.div_ceil(BLOCK)) as u64;
        let of_all = |cost: u64| cost * all / blocks.max(1);
        let costs = Costs {
            middle: costs.middle.map(of_all),
            coarse: costs.coarse.map(of_all),
        };
        // A new scene: predicting from the picture before saves under a tenth, where it cost
        // half as much for the picture before, or saved a fifth more of that one. Fast motion
        // within a scene does neither from one picture to the next.
        let [intra, inter] = costs.middle;
        let cut = |b: &Half| {
            let [before_intra, before_inter] = b.costs;
            let saved_more = (intra - inter.min(intra)) * before_intra * 5 + intra * before_intra
                < (before_intra - before_inter.min(before_intra)) * intra * 5;
            inter * 10 > intra * 9 && (inter > 2 * before_inter || saved_more)
        };
        let new = before.is_none_or(cut);
        half.costs = costs.middle;
        let details: i64 = parts.iter().map(|p| i64::from(p.detail)).sum();
        let usual = (details / parts.len().max(1) as i64) as i32;
        Self {
            half: Arc::new(half),
            costs,
            new,
            parts,
            across,
            usual,
        }
    }
}

/// How much detail the 16x16 luma samples of `source` at (`x`, `y`) have, of `depth` bits: the
/// mean of the logarithms of its 8x8 blocks' variances, in 64ths.
fn detail<T: Sample>(source: &Source<T>, [x, y]: [usize; 2], depth: u32) -> i32 {
    let Some(luma) = source.planes.first() else {
        return 0;
    };
    let mut sums = [[0u32; 2]; 4];
    for (i, line) in luma.lines_from(x, y).take(16).enumerate() {
        for (j, eight) in line.as_chunks::<8>().0.iter().take(2).enumerate() {
            let (mut sum, mut squares) = (0, 0);
            for &v in eight {
                let v = Into::<u32>::into(v) >> (depth - 8);
                (sum, squares) = (sum + v, squares + v * v);
            }
            if let Some(both) = sums.get_mut(i / 8 * 2 + j) {
                *both = [both[0] + sum, both[1] + squares];
            }
        }
    }
    let logs = sums.map(|[sum, squares]| rate(squares - sum * sum / 64, FLAT));
    (logs.iter().sum::<u64>() / 4) as i32
}

impl Half {
    /// The squares that the block at (`x`, `y`) leaves predicted from itself: from its mean,
    /// or from the samples to its left or above it repeated, whichever leaves least.
    fn within(&self, x: isize, y: isize) -> u32 {
        let Some(block) = self.block(x, y) else {
            return 0;
        };
        let lines: Vec<&[u8]> = block.collect();
        let sum: u32 = lines
            .iter()
            .flat_map(|l| l.iter())
            .map(|&v| u32::from(v))
            .sum();
        let mean = [((sum + 32) >> 6) as u8; BLOCK];
        let flat = squares(lines.iter().copied(), std::iter::repeat_n(&mean[..], BLOCK));
        // The line above and the column to the left, where there are any.
        let above = self.block(x, y - 1).and_then(|mut b| b.next());
        let down = above.map_or(u32::MAX, |above| {
            squares(lines.iter().copied(), std::iter::repeat_n(above, BLOCK))
        });
        let across = self.block(x - 1, y).map_or(u32::MAX, |left| {
            let mut sum = 0;
            for (line, left) in lines.iter().zip(left) {
                let from = [left.first().copied().unwrap_or(0); BLOCK];
                sum += squares(std::iter::once(*line), std::iter::once(&from[..]));
            }
            sum
        });
        flat.min(down).min(across)
    }

    /// What is best around `best`, what [`Half::from`] gives for the block at (`x`, `y`), in half
    /// samples: means of two or four neighbours.
    fn finer(&self, before: &Self, [x, y]: [isize; 2], best: (u32, [i16; 2])) -> (u32, [i16; 2]) {
        const WIDE: usize = BLOCK + 2;
        let (mut least, [mx, my]) = best;
        let mut moved = [2 * mx, 2 * my];
        let [left, top] = [x + isize::from(mx) - 1, y + isize::from(my) - 1];
        let inside = left >= 0
            && top >= 0
            && left as usize + WIDE <= before.wide
            && top as usize + WIDE <= before.high;
        let Some(block) = self.place(x, y).filter(|_| inside) else {
            return (least, moved);
        };
        // The samples around the best place, and one more to each side.
        let around = Lines::from(&before.samples, before.wide, [left as usize, top as usize]);
        let mut near = [[0u16; WIDE]; WIDE];
        for (to, from) in near.iter_mut().flatten().zip(
            around
                .iter()
                .take(WIDE)
                .flat_map(|line| line.get(..WIDE).unwrap_or_default()),
        ) {
            *to = u16::from(*from);
        }
        for (dx, dy) in [
            (0, -1),
            (-1, 0),
            (1, 0),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ] {
            let first = |d: i16| if d < 0 { 0 } else { 1 };
            let (ax, bx) = (first(dx), first(dx) + usize::from(dx != 0));
            let rows = near.iter().skip(first(dy));
            let pairs = rows.clone().zip(rows.skip(usize::from(dy != 0)));
            let mut sum = 0;
            for (line, (a, b)) in lines(block).zip(pairs) {
                let part = |row: &[u16; WIDE], x: usize| -> [u16; BLOCK] {
                    let part = row.get(x..).and_then(|part| part.first_chunk());
                    part.copied().unwrap_or_default()
                };
                let four = [part(a, ax), part(a, bx), part(b, ax), part(b, bx)];
                for (n, &v) in line.iter().enumerate().take(BLOCK) {
                    let mean: u16 = four
                        .iter()
                        .map(|part| part.get(n).copied().unwrap_or(0))
                        .sum();
                    let d = i32::from(v) - i32::from((mean + 2) >> 2);
                    sum += (d * d) as u32;
                }
            }
            if sum < least {
                (least, moved) = (sum, [2 * mx + dx, 2 * my + dy]);
            }
        }
        (least, moved)
    }

    /// The squares that the block at `at` leaves predicted from `before`, and how far from
    /// its own place: searched from there and from `start` by steps of two samples, then one.
    fn from(&self, before: &Self, [x, y]: [isize; 2], start: [i16; 2]) -> (u32, [i16; 2]) {
        let Some(block) = self.place(x, y) else {
            return (u32::MAX, [0; 2]);
        };
        let level = simd::level();
        // Where the best block is, its absolute differences, and the block.
        let mut best = ([0isize; 2], u32::MAX, None);
        let look = |to: [isize; 2], best: &mut ([isize; 2], u32, Option<_>)| {
            if to.iter().any(|v| v.abs() > REACH) {
                return;
            }
            if let Some(other) = before.place(x + to[0], y + to[1]) {
                let sum = simd::sad(level, block, other, [BLOCK; 2], u64::from(best.1));
                if sum < best.1 {
                    *best = (to, sum, Some(other));
                }
            }
        };
        look([0; 2], &mut best);
        look(start.map(isize::from), &mut best);
        for step in [2isize, 2, 2, 1, 1] {
            let [cx, cy] = best.0;
            for [dx, dy] in [[step, 0], [-step, 0], [0, step], [0, -step]] {
                look([cx + dx, cy + dy], &mut best);
            }
        }
        let left = best.2.map(|other| squares(lines(block), lines(other)));
        (left.unwrap_or(u32::MAX), best.0.map(|v| v as i16))
    }
}
