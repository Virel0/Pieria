//! A first look at each picture, before its place in the stream is chosen: how well it is
//! predicted from the one before it and from itself, measured on the picture at half its width
//! and height, whose 8x8 blocks are the macroblocks.
//!
//! A cost stands for bits. A residual of mean square `e` takes about `log2(1 + e / D)` halves
//! of a bit a sample at the distortion `D`, the rate of Gaussian noise (Shannon, "A
//! mathematical theory of communication", 1948, part V) but for the 1, which keeps it from
//! going below 0. Of the sizes, measures and constants tried, this said best what pictures then
//! took (`docs/benchmarks/2026-12-25-h264-look-ahead.md`).

use std::sync::OnceLock;

use crate::even;
use crate::mb::Vector;
use crate::pixels::{mean, sad, sad_plane, squares};
use crate::source::Source;

/// Samples a block's side has at half size.
const SIDE: usize = 8;

/// The most steps of the search around the best of the vectors it starts from.
const STEPS: usize = 12;

/// The most whole samples a vector goes each way, at half size.
const REACH: i16 = 64;

/// The macroblocks a picture has from which on every other one stands for them all.
const MANY: usize = 900;

/// What a macroblock costs when a prediction leaves nothing, so that still pictures don't cost
/// nothing: the best of what was tried from 0 to 128.
const LEAST: u32 = 1;

/// The binary logarithm of the squares' sum over a block at which a sample's mean square is the
/// distortion, 16: for telling what a picture is predicted from.
const EVEN: u32 = 10;

/// The same, 64 and 4096, for the bits at the quantisers 30 and 51, whose steps are about eleven
/// times apart.
const MIDDLE: u32 = 12;
const COARSE: u32 = 18;

/// What a block costs whose prediction leaves squares adding up to `left`: 64 times
/// `log2(1 + left / 2^even)`, straight between whole logarithms.
pub(crate) fn rate(left: u32, even: u32) -> u32 {
    let x = left.saturating_add(1 << even);
    let whole = x.ilog2();
    // The part past the power of two, in sixty-fourths of it.
    64 * (whole - even) + ((x - (1 << whole)) >> (whole - 6))
}

/// What a picture costs to predict, each macroblock's [`rate`] added up.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Costs {
    /// Each macroblock from the samples beside it.
    pub(crate) intra: u64,
    /// Each macroblock from another picture, or from the samples beside it where that is less.
    pub(crate) inter: u64,
    /// Both again as far as they are left at the quantiser 30, and at the coarsest: what stands
    /// for a picture's bits.
    pub(crate) middle: [u64; 2],
    pub(crate) coarse: [u64; 2],
}

impl Costs {
    /// What `all` macroblocks cost if `some` of them cost this.
    fn of_all(self, some: u64, all: u64) -> Self {
        let of = |cost: u64| cost * all / some.max(1);
        Self {
            intra: of(self.intra),
            inter: of(self.inter),
            middle: self.middle.map(of),
            coarse: self.coarse.map(of),
        }
    }
}

/// What is found of a picture against another.
#[derive(Debug)]
struct Found {
    costs: Costs,
    /// By macroblock.
    vectors: Vec<Vector>,
    /// The squares the vector of each leaves, or [`NOTHING`].
    left: Vec<u32>,
}

/// Stands for what is left of a macroblock that the samples beside it predict better.
pub(crate) const NOTHING: u32 = u32::MAX;

/// The rounded means of the pairs of `above` and those of `below` under them, as far as `out` and
/// both go. A function of its own and each pair taken as one number of 16 bits, so that the
/// compiler knows `out` apart from the lines and makes sixteen means at a time: in its place in
/// [`Look::new`] it made them one by one on x86-64.
#[inline(never)]
fn halved(out: &mut [u8], above: &[[u8; 2]], below: &[[u8; 2]]) {
    for ((out, &above), &below) in out.iter_mut().zip(above).zip(below) {
        let (above, below) = (u16::from_le_bytes(above), u16::from_le_bytes(below));
        let sum = (above & 0xFF) + (above >> 8) + (below & 0xFF) + (below >> 8);
        *out = ((sum + 2) >> 2) as u8;
    }
}

/// What is told of a picture by all its samples.
#[derive(Debug)]
struct Whole {
    /// How many samples have each value, by fours: of every other line of a large picture.
    tones: [u32; 64],
    /// The sum of each column, and of each line.
    sums: [Vec<u32>; 2],
}

/// A picture at half size, whole macroblocks of it, the last samples repeated past its edges.
#[derive(Debug, Default)]
pub(crate) struct Look {
    y: Vec<u8>,
    columns: usize,
    rows: usize,
    /// How much detail its macroblocks have on average ([`even::usual`]).
    pub(crate) detail: i32,
    /// What it is in all, worked out by the first thread to ask.
    whole: OnceLock<Whole>,
    /// Against the picture before it.
    found: OnceLock<Found>,
}

impl Look {
    /// `source` at half size, of `columns` × `rows` macroblocks.
    pub(crate) fn new(source: &Source, (columns, rows): (usize, usize)) -> Self {
        let planes = source.planes();
        let (luma, stride) = (planes.luma, SIDE * columns);
        let mut y = vec![0; stride * SIDE * rows];
        for (n, out) in y.chunks_exact_mut(stride.max(1)).enumerate() {
            let above = luma.line(2 * n).as_chunks::<2>().0;
            let below = luma.line(2 * n + 1).as_chunks::<2>().0;
            halved(out, above, below);
            let (inside, past) = out.split_at_mut(above.len().min(stride));
            past.fill(inside.last().copied().unwrap_or(0));
        }
        Self {
            y,
            whole: OnceLock::new(),
            columns,
            rows,
            detail: even::usual(&planes, (columns, rows)),
            found: OnceLock::new(),
        }
    }

    /// One that can't be, of more rows than there is memory for: looking at it stops the thread.
    #[cfg(test)]
    pub(crate) fn impossible() -> Self {
        Self {
            columns: 1,
            rows: 1 << 62,
            ..Self::default()
        }
    }

    fn whole(&self) -> &Whole {
        self.whole.get_or_init(|| {
            let stride = SIDE * self.columns;
            // Counted in four tables by turns, so that neighbours of one tone don't wait for
            // each other's count.
            let mut tones = [[0u32; 64]; 4];
            let mut sums = [vec![0; stride], Vec::with_capacity(SIDE * self.rows)];
            let [across, down] = &mut sums;
            let every = self.every();
            for (n, line) in self.y.chunks_exact(stride.max(1)).enumerate() {
                for (&s, sum) in line.iter().zip(across.iter_mut()) {
                    *sum += u32::from(s);
                }
                let counted = if n.is_multiple_of(every) { line } else { &[] };
                let (fours, rest) = counted.as_chunks::<4>();
                for four in fours.iter().map(<[u8; 4]>::as_slice).chain([rest]) {
                    for (tones, &s) in tones.iter_mut().zip(four) {
                        if let Some(count) = tones.get_mut(usize::from(s / 4)) {
                            *count += 1;
                        }
                    }
                }
                down.push(line.iter().map(|&s| u32::from(s)).sum());
            }
            let [mut tones, others @ ..] = tones;
            for other in others {
                for (count, more) in tones.iter_mut().zip(other) {
                    *count += more;
                }
            }
            Whole { tones, sums }
        })
    }

    /// Its costs against the picture before it, once [`Look::measure`] has run.
    pub(crate) fn costs(&self) -> Option<Costs> {
        self.found.get().map(|found| found.costs)
    }

    /// The vectors of macroblock row `row` against the picture before it, in whole samples at
    /// half size, once [`Look::measure`] has run.
    pub(crate) fn vectors(&self, row: usize) -> &[Vector] {
        let all = self.found.get().map_or(&[][..], |found| &found.vectors);
        all.chunks(self.columns.max(1)).nth(row).unwrap_or_default()
    }

    /// The same for the macroblock at (`column`, `row`), and the sum of the squares it leaves:
    /// [`NOTHING`] where the samples beside it do better.
    pub(crate) fn moved(&self, (column, row): (usize, usize)) -> (Vector, u32) {
        let at = row * self.columns + column;
        let found = self.found.get();
        let of = found.and_then(|f| f.vectors.get(at).copied().zip(f.left.get(at).copied()));
        of.unwrap_or(([0; 2], NOTHING))
    }

    /// Its columns and rows of macroblocks.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    /// How many macroblocks it has.
    pub(crate) fn blocks(&self) -> u64 {
        (self.columns * self.rows) as u64
    }

    /// How much its tones differ from `other`'s, from 0 for the same ones to 256 for none in
    /// common.
    pub(crate) fn apart(&self, other: &Look) -> u32 {
        let pairs = self.whole().tones.iter().zip(&other.whole().tones);
        let apart: u64 = pairs.map(|(&a, &b)| u64::from(a.abs_diff(b))).sum();
        let counted = (self.y.len() / self.every()) as u64;
        (128 * apart / counted.max(1)) as u32
    }

    /// The way most of it has moved since `other`, by where the sums of its columns and of its
    /// lines are found again.
    fn drift(&self, other: &Look) -> Vector {
        let [across, down] = &self.whole().sums;
        let [across_other, down_other] = &other.whole().sums;
        [moved(across, across_other), moved(down, down_other)]
    }

    /// Works out what there is to find, from nothing but itself if there is no picture `before` it.
    pub(crate) fn measure(&self, before: Option<&Look>) {
        self.found.get_or_init(|| self.find(before, self.every()));
    }

    /// Where the block of `N` samples a side at (`x`, `y`) starts in `y`, if it is all in the
    /// picture.
    #[inline(always)]
    fn place<const N: usize>(&self, x: isize, y: isize) -> Option<usize> {
        let stride = SIDE * self.columns;
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x + N <= stride && y + N <= SIDE * self.rows).then_some(y * stride + x)
    }

    /// The samples of the block at (`x`, `y`), if they are all in the picture.
    #[inline(always)]
    fn block(&self, x: isize, y: isize) -> Option<[&[u8; SIDE]; SIDE]> {
        self.square(x, y)
    }

    /// The same for one of `N` samples a side.
    #[inline(always)]
    fn square<const N: usize>(&self, x: isize, y: isize) -> Option<[&[u8; N]; N]> {
        let start = self.place::<N>(x, y)?;
        let mut out = [&[0; N]; N];
        for (n, out) in out.iter_mut().enumerate() {
            *out = self
                .y
                .get(start + n * SIDE * self.columns..)?
                .first_chunk()?;
        }
        Some(out)
    }

    /// About what predicting it from `other` costs, by a quarter of what [`Look::against`] goes by.
    pub(crate) fn roughly(&self, other: &Look) -> Costs {
        self.by_some(Some(other), 4 * self.every()).0
    }

    /// The costs of predicting it from `other`, and each macroblock's vector.
    pub(crate) fn against(&self, other: Option<&Look>) -> (Costs, Vec<Vector>) {
        self.by_some(other, self.every())
    }

    /// How many macroblocks there are for each that is looked at.
    fn every(&self) -> usize {
        if self.rows * self.columns < MANY {
            1
        } else {
            2
        }
    }

    /// The same by one macroblock in `every`.
    fn by_some(&self, other: Option<&Look>, every: usize) -> (Costs, Vec<Vector>) {
        let found = self.find(other, every);
        (found.costs, found.vectors)
    }

    /// What is found of it against `other` by one macroblock in `every`, spread over all rows and
    /// columns as new things come in at the edges: the others have what the one before has.
    fn find(&self, other: Option<&Look>, every: usize) -> Found {
        let (mut costs, mut looked) = (Costs::default(), 0);
        let mut vectors: Vec<Vector> = Vec::with_capacity(self.rows * self.columns);
        let mut all_left = Vec::with_capacity(self.rows * self.columns);
        let drift = other.map_or([0; 2], |other| self.drift(other));
        for row in 0..self.rows {
            let (mut left, mut leaves) = ([0; 2], NOTHING);
            for column in 0..self.columns {
                if !(3 * row + column).is_multiple_of(every) {
                    vectors.push(left);
                    all_left.push(leaves);
                    continue;
                }
                looked += 1;
                let at = ((SIDE * column) as isize, (SIDE * row) as isize);
                let block = self.block(at.0, at.1);
                let block = block.map_or([[0; SIDE]; SIDE], |lines| lines.map(|line| *line));
                let intra = self.intra(&block, at);
                let mut inter = intra;
                if let Some(other) = other {
                    // Above and right of the last column is the first of this row, which does.
                    let above = vectors.len().checked_sub(self.columns);
                    let near = |n: usize| {
                        let at = above.map(|above| above + n);
                        at.and_then(|at| vectors.get(at))
                            .copied()
                            .unwrap_or_default()
                    };
                    let (mv, cost) = other.search(&block, at, [left, near(0), near(1), drift]);
                    left = mv;
                    leaves = if cost <= intra { cost } else { NOTHING };
                    inter = inter.min(cost);
                }
                costs.intra += u64::from(rate(intra, EVEN) + LEAST);
                costs.inter += u64::from(rate(inter, EVEN) + LEAST);
                for (sum, left) in costs.middle.iter_mut().zip([intra, inter]) {
                    *sum += u64::from(rate(left, MIDDLE) + LEAST);
                }
                for (sum, left) in costs.coarse.iter_mut().zip([intra, inter]) {
                    *sum += u64::from(rate(left, COARSE));
                }
                vectors.push(left);
                all_left.push(leaves);
            }
        }
        Found {
            costs: costs.of_all(looked, self.blocks()),
            vectors,
            left: all_left,
        }
    }

    /// What the best of a flat, a vertical and a horizontal prediction leaves of the block at
    /// (`x`, `y`).
    fn intra(&self, block: &[[u8; SIDE]; SIDE], (x, y): (isize, isize)) -> u32 {
        let above = self.block(x, y - SIDE as isize).map(|[.., last]| *last);
        let left = self.block(x - SIDE as isize, y).map(|lines| {
            lines.map(|line| {
                let [.., last] = *line;
                last
            })
        });
        let sum =
            |side: Option<[u8; SIDE]>| side.map(|s| s.iter().map(|&s| u32::from(s)).sum::<u32>());
        let mean = match (sum(above), sum(left)) {
            (Some(a), Some(b)) => (a + b + 8) >> 4,
            (Some(a), None) | (None, Some(a)) => (a + 4) >> 3,
            _ => 128,
        };
        let mut best = [[mean as u8; SIDE]; SIDE];
        let mut least = sad(block, &best.each_ref());
        let ways = [
            above.map(|line| [line; SIDE]),
            left.map(|lines| lines.map(|s| [s; SIDE])),
        ];
        for way in ways.into_iter().flatten() {
            let cost = sad(block, &way.each_ref());
            if cost < least {
                (best, least) = (way, cost);
            }
        }
        squares(block, &best)
    }

    /// The best vector found from `starts` for `block`, which lies at (`x`, `y`) of the picture
    /// predicted, and what it leaves.
    fn search(
        &self,
        block: &[[u8; SIDE]; SIDE],
        (x, y): (isize, isize),
        starts: [Vector; 4],
    ) -> (Vector, u32) {
        let stride = SIDE * self.columns;
        let cost = |mv: Vector| {
            if mv.iter().any(|v| v.unsigned_abs() > REACH as u16) {
                return u32::MAX;
            }
            let start = self.place::<SIDE>(x + isize::from(mv[0]), y + isize::from(mv[1]));
            start.map_or(u32::MAX, |start| sad_plane(block, &self.y, start, stride))
        };
        let mut best = ([0; 2], cost([0; 2]));
        let mut tried = [0; 2];
        for start in starts {
            if start != [0; 2] && start != tried {
                tried = start;
                let cost = cost(start);
                if cost < best.1 {
                    best = (start, cost);
                }
            }
        }
        for _ in 0..STEPS {
            let [cx, cy] = best.0;
            for [dx, dy] in [[0, -1], [-1, 0], [1, 0], [0, 1]] {
                let mv = [cx + dx, cy + dy];
                let cost = cost(mv);
                if cost < best.1 {
                    best = (mv, cost);
                }
            }
            if best.0 == [cx, cy] {
                break;
            }
        }
        let (mv, _) = best;
        let left = self.between(block, (x + isize::from(mv[0]), y + isize::from(mv[1])));
        (mv, left)
    }

    /// What the best prediction from the block at (`x`, `y`) or the places half a sample from
    /// it leaves of `block`: a whole sample's step at full size is half of one here.
    fn between(&self, block: &[[u8; SIDE]; SIDE], (x, y): (isize, isize)) -> u32 {
        let Some(whole) = self.block(x, y).map(|lines| lines.map(|line| *line)) else {
            return u32::MAX;
        };
        // Mostly it and all around it is there at once.
        let around: Option<[&[u8; SIDE + 2]; SIDE + 2]> = self.square(x - 1, y - 1);
        let at = |dx: isize, dy: isize| match &around {
            Some(around) => {
                let mut out = [[0; SIDE]; SIDE];
                let lines = around.get((1 + dy) as usize..).unwrap_or_default();
                for (out, line) in out.iter_mut().zip(lines) {
                    let from = line.get((1 + dx) as usize..);
                    *out = *from.and_then(<[u8]>::first_chunk).unwrap_or(out);
                }
                Some(out)
            }
            None => Some(self.block(x + dx, y + dy)?.map(|line| *line)),
        };
        let mut best = (sad(block, &whole.each_ref()), whole);
        let mut try_at = |prediction: Option<[[u8; SIDE]; SIDE]>| {
            let cost = prediction.map(|p| sad(block, &p.each_ref()));
            if let (Some(cost), Some(prediction)) = (cost, prediction)
                && cost < best.0
            {
                best = (cost, prediction);
                return true;
            }
            false
        };
        let across = [-1, 1].map(|dx| try_at(at(dx, 0).map(|p| mean(p, &whole))));
        let down = [-1, 1].map(|dy| try_at(at(0, dy).map(|p| mean(p, &whole))));
        // Half a sample both ways, towards the better of each two.
        let way = |[_, after]: [bool; 2]| if after { 1 } else { -1 };
        if across != [false; 2] || down != [false; 2] {
            let (dx, dy) = (way(across), way(down));
            let four = at(dx, 0).zip(at(0, dy)).zip(at(dx, dy));
            try_at(four.map(|((a, b), c)| mean(mean(whole, &a), &mean(b, &c))));
        }
        squares(block, &best.1)
    }
}

/// How far on from their places in `before` the `sums` are found, at most [`REACH`] either way and
/// with at least half of them in both.
fn moved(sums: &[u32], before: &[u32]) -> i16 {
    let reach = REACH.min((sums.len() / 2) as i16);
    let mut best = (0, u64::MAX, 1);
    for by in std::iter::once(0).chain(-reach..=reach) {
        let skip = usize::from(by.unsigned_abs());
        let (a, b) = if by < 0 { (skip, 0) } else { (0, skip) };
        let (a, b) = (sums.get(a..), before.get(b..));
        let left = apart(a.unwrap_or_default(), b.unwrap_or_default());
        let count = (sums.len() - skip) as u64;
        // The least for each of those compared.
        if u128::from(left) * u128::from(best.2) < u128::from(best.1) * u128::from(count) {
            best = (by, left, count);
        }
    }
    best.0
}

/// The sum of absolute differences of `a` and `b` as far as both go. A picture's sums are below
/// 2^23, so that those of some of them fit 32 bits, in which the compiler does several at once.
fn apart(a: &[u32], b: &[u32]) -> u64 {
    let of = |(a, b): (&[u32], &[u32])| {
        let pairs = a.iter().zip(b);
        u64::from(pairs.map(|(&a, &b)| a.abs_diff(b)).sum::<u32>())
    };
    a.chunks(64).zip(b.chunks(64)).map(of).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A look at a picture of 5 × 4 macroblocks but for two columns and lines, whose luma
    /// sample at (x, y) is `of(x, y)`.
    fn look(of: impl Fn(usize, usize) -> u8) -> Look {
        let (width, height) = (78, 62);
        let samples = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let y: Vec<u8> = samples.map(|(x, y)| of(x, y)).collect();
        let source = Source::of(&y, &[], width);
        Look::new(&source, (5, 4))
    }

    fn wave(x: usize, y: usize) -> u8 {
        let (x, y) = (x as f64, y as f64);
        (128.0 + 60.0 * (x / 7.0 + y / 13.0).sin() + 50.0 * (y / 6.0 - x / 17.0).cos()) as u8
    }

    #[test]
    fn half_size_is_the_mean_of_four_with_the_edges_repeated() {
        let l = look(|x, y| (2 * x + 3 * (y / 2)) as u8);
        assert_eq!((l.y.len(), l.columns, l.rows), (40 * 32, 5, 4));
        // The mean of 4x and 4x + 2 is 4x + 1.
        assert_eq!((l.y[0], l.y[1], l.y[40]), (1, 5, 4));
        assert_eq!((l.y[38], l.y[39]), (153, 153));
        assert_eq!(l.y[31 * 40..], l.y[30 * 40..31 * 40]);
    }

    #[test]
    fn moved_pictures_cost_little_and_new_ones_as_much_as_alone() {
        let first = look(wave);
        let moved = look(|x, y| wave(x + 6, y + 4));
        moved.measure(Some(&first));
        let costs = moved.costs().unwrap();
        // Of the 20 macroblocks 8 are partly new, at the right and the bottom.
        assert!(5 * costs.inter < 2 * costs.intra, "{costs:?}");
        assert_eq!((moved.vectors(1)[2], moved.vectors(4)), ([3, 2], &[][..]));
        let noise = look(|x, y| ((x * 7_919) ^ (y * 104_729) ^ (x * y * 31)) as u8);
        let (costs, _) = noise.against(Some(&first));
        assert!(10 * costs.inter > 9 * costs.intra, "{costs:?}");
        let (alone, _) = noise.against(None);
        assert_eq!((alone.intra, alone.inter), (costs.intra, costs.intra));
        // Nothing to predict costs the least there is.
        let (flat, _) = look(|_, _| 128).against(Some(&look(|_, _| 128)));
        assert_eq!(flat.inter, 20 * u64::from(LEAST));
    }

    #[test]
    fn some_macroblocks_of_a_large_picture_cost_what_all_do() {
        let size = (40, 24);
        let picture = |of: &dyn Fn(usize, usize) -> u8| {
            let samples = (0..384).flat_map(|y| (0..640).map(move |x| (x, y)));
            let y: Vec<u8> = samples.map(|(x, y)| of(x, y)).collect();
            let source = Source::of(&y, &[], 640);
            Look::new(&source, size)
        };
        // Waves that move, with grain that is another every time, the more the further down.
        let grain =
            |x: usize, y: usize, n: usize| (x * 7_919 + y * 104_729 + n) * 31 % 251 * y / 6000;
        let [first, moved] = [0, 1].map(|n| {
            picture(&|x, y| wave(x + 6 * n, y + 4 * n).saturating_add(grain(x, y, n * 77) as u8))
        });
        assert_eq!(moved.every(), 2);
        let (all, _) = moved.by_some(Some(&first), 1);
        let (some, vectors) = moved.against(Some(&first));
        for of in [&some, &moved.roughly(&first)] {
            let pairs = [(of.intra, all.intra), (of.inter, all.inter)];
            let coarse = of.coarse.into_iter().zip(all.coarse);
            let middle = of.middle.into_iter().zip(all.middle);
            for (of, all) in pairs.into_iter().chain(middle).chain(coarse) {
                // A tenth of a unit for each is next to nothing: a logarithm more is 64.
                let much = 8 * all + 10 * moved.blocks();
                assert!(100 * of.abs_diff(all) <= much, "{of} {all}");
            }
        }
        // Those between have the vectors beside them.
        assert_eq!(
            (vectors.len(), &vectors[202..205]),
            (40 * 24, &[[3, 2]; 3][..])
        );
    }
}
