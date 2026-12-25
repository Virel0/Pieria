//! A first look at each picture, before its place in the stream is chosen: how well it is
//! predicted from the one before it and from itself, measured on the picture at half its width
//! and height, whose 8x8 blocks are the macroblocks.

use std::sync::OnceLock;

use crate::mb::Vector;
use crate::pixels::{mean, sad, satd};
use crate::plane::Source;

/// Samples a block's side has at half size.
const SIDE: usize = 8;

/// The most steps of the search around the best of the vectors it starts from.
const STEPS: usize = 12;

/// The most whole samples a vector goes each way, at half size.
const REACH: i16 = 64;

/// What the levels of a macroblock are about worth when a prediction leaves nothing, so that
/// still pictures don't cost nothing.
const LEAST: u32 = 4;

/// What a picture costs to predict: sums of absolute transformed differences at half size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Costs {
    /// Each macroblock from the samples beside it.
    pub(crate) intra: u64,
    /// Each macroblock from another picture, or from the samples beside it where that is less.
    pub(crate) inter: u64,
}

/// A picture at half size, whole macroblocks of it, the last samples repeated past its edges.
#[derive(Debug, Default)]
pub(crate) struct Look {
    y: Vec<u8>,
    columns: usize,
    rows: usize,
    /// Against the picture before it: the costs, and the vector of each macroblock.
    found: OnceLock<(Costs, Vec<Vector>)>,
}

impl Look {
    /// `source` at half size, of `columns` × `rows` macroblocks.
    pub(crate) fn new(source: &Source, (columns, rows): (usize, usize)) -> Self {
        let (width, stride) = (source.width, SIDE * columns);
        let lines = (source.y.len() / width.max(1)).max(1);
        let mut y = Vec::with_capacity(stride * SIDE * rows);
        for n in 0..SIDE * rows {
            let line = |n: usize| {
                let start = n.min(lines - 1) * width;
                source.y.get(start..start + width).unwrap_or_default()
            };
            let above = line(2 * n).as_chunks::<2>().0;
            let below = line(2 * n + 1).as_chunks::<2>().0;
            let pairs = above.iter().zip(below);
            let mean = |(&[a, b], &[c, d]): (&[u8; 2], &[u8; 2])| {
                ((u16::from(a) + u16::from(b) + u16::from(c) + u16::from(d) + 2) >> 2) as u8
            };
            let end = y.len() + stride;
            y.extend(pairs.map(mean).take(stride));
            let last = y.last().copied().unwrap_or(0);
            y.resize(end, last);
        }
        Self {
            y,
            columns,
            rows,
            found: OnceLock::new(),
        }
    }

    /// Its costs against the picture before it, once [`Look::measure`] has run.
    pub(crate) fn costs(&self) -> Option<Costs> {
        self.found.get().map(|(costs, _)| *costs)
    }

    /// The vectors of macroblock row `row` against the picture before it, in whole samples at
    /// half size, once [`Look::measure`] has run.
    pub(crate) fn vectors(&self, row: usize) -> &[Vector] {
        let all = self.found.get().map_or(&[][..], |(_, vectors)| vectors);
        all.chunks(self.columns.max(1)).nth(row).unwrap_or_default()
    }

    /// Works out what there is to find, from nothing but itself if there is no picture `before` it.
    pub(crate) fn measure(&self, before: Option<&Look>) {
        self.found.get_or_init(|| self.against(before));
    }

    /// The samples of the block at (`x`, `y`), if they are all in the picture.
    #[inline(always)]
    fn block(&self, x: isize, y: isize) -> Option<[&[u8; SIDE]; SIDE]> {
        let stride = SIDE * self.columns;
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x + SIDE > stride {
            return None;
        }
        let mut out = [&[0; SIDE]; SIDE];
        let mut lines = self.y.get(y * stride..)?.chunks_exact(stride);
        for out in &mut out {
            *out = lines.next()?.get(x..)?.first_chunk()?;
        }
        Some(out)
    }

    /// The costs of predicting it from `other`, and each macroblock's vector.
    pub(crate) fn against(&self, other: Option<&Look>) -> (Costs, Vec<Vector>) {
        let mut costs = Costs { intra: 0, inter: 0 };
        let mut vectors: Vec<Vector> = Vec::with_capacity(self.rows * self.columns);
        for row in 0..self.rows {
            let mut left = [0; 2];
            for column in 0..self.columns {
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
                    let (mv, cost) = other.search(&block, at, [left, near(0), near(1)]);
                    left = mv;
                    inter = inter.min(cost);
                }
                costs.intra += u64::from(intra + LEAST);
                costs.inter += u64::from(inter + LEAST);
                vectors.push(left);
            }
        }
        (costs, vectors)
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
        satd(block, &best)
    }

    /// The best vector found from `starts` for `block`, which lies at (`x`, `y`) of the picture
    /// predicted, and what it leaves.
    fn search(
        &self,
        block: &[[u8; SIDE]; SIDE],
        (x, y): (isize, isize),
        starts: [Vector; 3],
    ) -> (Vector, u32) {
        let at = |[dx, dy]: Vector| self.block(x + isize::from(dx), y + isize::from(dy));
        let cost = |mv: Vector| {
            let far = mv.iter().any(|v| v.unsigned_abs() > REACH as u16);
            let rows = if far { None } else { at(mv) };
            rows.map_or(u32::MAX, |rows| sad(block, &rows))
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
        let at = |dx, dy| Some(self.block(x + dx, y + dy)?.map(|line| *line));
        let Some(whole) = at(0, 0) else {
            return u32::MAX;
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
        satd(block, &best.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A look at a picture of 5 × 4 macroblocks but for two columns and lines, whose luma
    /// sample at (x, y) is `of(x, y)`.
    fn look(of: impl Fn(usize, usize) -> u8) -> Look {
        let (width, height) = (78, 62);
        let samples = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let source = Source {
            y: samples.map(|(x, y)| of(x, y)).collect(),
            c: Vec::new(),
            width,
        };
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
        assert!(3 * costs.inter < costs.intra, "{costs:?}");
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
}
