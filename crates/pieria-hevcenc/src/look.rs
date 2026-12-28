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
use crate::plane::Source;
use crate::sample::Sample;

/// Blocks at half size are 8 samples across: 16 of the picture's.
const BLOCK: usize = 8;

/// The binary logarithms of the distortions costs are counted at: for the bits at a middle
/// quantiser and at the coarsest.
const MIDDLE: u32 = 12;
const COARSE: u32 = 18;

/// How far a block is looked for in the picture before, in samples at half size.
const REACH: isize = 12;

/// What a block costs whose prediction leaves squares adding up to `left`: 64 times
/// `log2(1 + left / 2^even)`, straight between whole logarithms.
fn rate(left: u32, even: u32) -> u64 {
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
}

impl Half {
    fn new<T: Sample>(source: &Source<T>, depth: u32) -> Self {
        let Some(luma) = source.planes.first() else {
            return Self {
                samples: Vec::new(),
                wide: 0,
                high: 0,
                costs: [0; 2],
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
        }
    }

    /// The lines of the block at (`x`, `y`), if it lies within the picture.
    fn block(&self, x: isize, y: isize) -> Option<impl Iterator<Item = &[u8]>> {
        let inside = x >= 0 && y >= 0;
        let (x, y) = (x as usize, y as usize);
        if !inside || x + BLOCK > self.wide || y + BLOCK > self.high {
            return None;
        }
        let lines = self.samples.chunks_exact(self.wide).skip(y).take(BLOCK);
        Some(lines.map(move |line| line.get(x..x + BLOCK).unwrap_or_default()))
    }
}

/// The squares, and the absolute values, of the differences of two blocks.
fn apart<'a>(a: impl Iterator<Item = &'a [u8]>, b: impl Iterator<Item = &'a [u8]>) -> (u32, u32) {
    let mut sums = (0, 0);
    for (a, b) in a.zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            let d = u32::from(a.abs_diff(b));
            sums = (sums.0 + d * d, sums.1 + d);
        }
    }
    sums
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
}

/// A block of 16x16 samples looked at.
#[derive(Debug, Clone, Copy)]
struct Part {
    /// What it costs to predict from itself.
    own: u64,
    /// What predicting it from the picture before leaves of that.
    left: u64,
    /// Where in that picture it is predicted from, in samples at half size from its place.
    moved: [i16; 2],
}

/// How much finer than its picture each coding tree block of 64 of `first` is coded, in steps
/// of the quantiser, for what the pictures `after` it are predicted from it: what a block
/// costs and what later blocks hand back to it goes on to where it is predicted from, by the
/// share that prediction saves (Yang, Zhu, Fan and Peng 2013 for how far a loss goes on), and
/// a block is coded a step finer for each doubling of what it is worth, up to four. On a
/// minute of film that gained 0.10 dB of SSIM at 1 Mbit/s and 0.09 at 2.5 for 1 % more bits or
/// none; two steps a doubling up to six gained 0.07 and nothing.
pub(crate) fn finer(first: &Look, after: &[&Look]) -> Vec<u8> {
    let count = first.parts.len();
    let across = first.across.max(1);
    let mut handed = vec![0u64; count];
    for look in after.iter().rev() {
        let mut on = vec![0u64; count];
        for (at, (part, &got)) in look.parts.iter().zip(&handed).enumerate() {
            let saved = part.own.saturating_sub(part.left);
            let share = (part.own + got) * saved / part.own.max(1);
            // The block of the picture before that most of it comes from.
            let [dx, dy] = part.moved.map(|v| (isize::from(v) + 4).div_euclid(8));
            let (x, y) = ((at % across) as isize + dx, (at / across) as isize + dy);
            let inside = x >= 0 && (x as usize) < across && y >= 0;
            let to = on
                .get_mut(y as usize * across + x as usize)
                .filter(|_| inside);
            if let Some(to) = to {
                *to += share;
            }
        }
        handed = on;
    }
    // By coding tree block: four blocks of 16 each way.
    let lines = count / across;
    let mut out = Vec::new();
    for y in (0..lines.max(1)).step_by(4) {
        for x in (0..across).step_by(4) {
            let (mut own, mut got) = (0u64, 0u64);
            for line in y..(y + 4).min(lines) {
                for column in x..(x + 4).min(across) {
                    let at = line * across + column;
                    own += first.parts.get(at).map_or(0, |p| p.own);
                    got += handed.get(at).copied().unwrap_or(0);
                }
            }
            // The binary logarithm of 1 + got / own, in whole steps.
            let steps = ((own + got) / own.max(1)).max(1).ilog2();
            out.push(steps.min(4) as u8);
        }
    }
    out
}

impl Look {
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

    /// Looks at `source`, of samples of `depth` bits, which follows `before`.
    pub(crate) fn new<T: Sample>(source: &Source<T>, depth: u32, before: Option<&Half>) -> Self {
        let mut half = Half::new(source, depth);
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
                let inter = inter.min(intra);
                parts.push(Part {
                    own: rate(intra, MIDDLE),
                    left: rate(inter, MIDDLE),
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
        Self {
            half: Arc::new(half),
            costs,
            new,
            parts,
            across,
        }
    }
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
        let flat = apart(lines.iter().copied(), std::iter::repeat_n(&mean[..], BLOCK)).0;
        // The line above and the column to the left, where there are any.
        let above = self.block(x, y - 1).and_then(|mut b| b.next());
        let down = above.map_or(u32::MAX, |above| {
            apart(lines.iter().copied(), std::iter::repeat_n(above, BLOCK)).0
        });
        let across = self.block(x - 1, y).map_or(u32::MAX, |left| {
            let mut sum = 0;
            for (line, left) in lines.iter().zip(left) {
                let from = [left.first().copied().unwrap_or(0); BLOCK];
                sum += apart(std::iter::once(*line), std::iter::once(&from[..])).0;
            }
            sum
        });
        flat.min(down).min(across)
    }

    /// The squares that the block at `at` leaves predicted from `before`, and how far from
    /// its own place: searched from there and from `start` by steps of two samples, then one.
    fn from(&self, before: &Self, [x, y]: [isize; 2], start: [i16; 2]) -> (u32, [i16; 2]) {
        let Some(block) = self.block(x, y) else {
            return (u32::MAX, [0; 2]);
        };
        let lines: Vec<&[u8]> = block.collect();
        let at = |[dx, dy]: [isize; 2]| {
            let within = dx.abs() <= REACH && dy.abs() <= REACH;
            let other = before.block(x + dx, y + dy).filter(|_| within);
            other.map(|other| apart(lines.iter().copied(), other))
        };
        let mut best = ([0isize; 2], at([0; 2]).unwrap_or((u32::MAX, u32::MAX)));
        let start = start.map(isize::from);
        if let Some(sums) = at(start).filter(|s| s.1 < best.1.1) {
            best = (start, sums);
        }
        for step in [2isize, 2, 2, 1, 1] {
            let [cx, cy] = best.0;
            for [dx, dy] in [[step, 0], [-step, 0], [0, step], [0, -step]] {
                let to = [cx + dx, cy + dy];
                if let Some(sums) = at(to).filter(|s| s.1 < best.1.1) {
                    best = (to, sums);
                }
            }
        }
        (best.1.0, best.0.map(|v| v as i16))
    }
}
