//! Choosing how a coding tree block is coded: each way tried costs its squared error plus the
//! price of its bits (Sullivan and Wiegand 1998), and a block is split in four where its
//! quarters cost less together.

use crate::cabac::{Contexts, Counter};
use crate::cu::{Cell, Cu, Pred};
use crate::inter::Reference;
use crate::params::{Kind, MERGE_MOST, MIN_LOG2};
use crate::picture::Picture;
use crate::pixels::Lines;
use crate::row::{Row, place};
use crate::sample::Sample;
use crate::simd;
use crate::syntax::{self, Env, Levels};
use crate::transform::Quantiser;
use crate::trial::{Lambda, Trial, quantisers};

mod inter;
mod intra;
mod motion;

/// A coding tree block's row and what it is coded with.
#[derive(Debug)]
pub(crate) struct Coding<'a, T> {
    /// The picture.
    pub(crate) pic: &'a Picture<T>,
    /// The pictures of list 0 and list 1.
    pub(crate) refs: [Option<Reference<'a, T>>; 2],
    /// The row.
    pub(crate) row: &'a mut Row<T>,
    /// How many lines of the reference pictures the row may read.
    pub(crate) ready: usize,
    /// How the coding tree block is quantised.
    pub(crate) hold: Hold,
    /// What bits are worth at its quantiser.
    pub(crate) lambda: Lambda,
}

/// How a coding tree block is quantised.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hold {
    /// Its luma quantiser, which its first unit with levels says.
    pub(crate) qp: u8,
    /// The quantiser of the units before that one: the block before's, or the slice's.
    pub(crate) before: u8,
    /// Whether a unit has said it.
    pub(crate) said: bool,
    /// Whether units go without levels, as the picture has no bits left for them.
    pub(crate) bare: bool,
    /// Whether the stream's coding tree blocks say their quantisers at all.
    pub(crate) deltas: bool,
}

/// A block of the coding tree: its place and size, and what its own bins start from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'c> {
    /// Its first luma sample.
    pub(crate) at: [usize; 2],
    /// Its size.
    pub(crate) log2: u32,
    /// The context variables before it.
    pub(crate) contexts: &'c Contexts,
    /// How many neighbours are split further, if the block says whether it is split.
    pub(crate) flag: Option<usize>,
}

impl Block<'_> {
    /// Its samples across.
    pub(crate) fn n(&self) -> usize {
        1 << self.log2
    }
}

/// Whether `best`, the best way found to code a block, is from another picture and leaves no
/// levels: no other way is tried then, nor the block's quarters.
fn settled(best: &Trial) -> bool {
    let inter = !matches!(best.cu.pred, Pred::Intra { .. });
    best.cost != u64::MAX && inter && best.cu.cbf == [0; 3]
}

impl<T: Sample> Coding<'_, T> {
    /// The quantisers of luma and chroma for the coding tree block's units, `intra` or not.
    pub(crate) fn quantisers(&self, intra: bool) -> [Quantiser; 2] {
        quantisers(self.hold.qp, self.pic.shape.depth, intra).map(|q| Quantiser {
            bare: self.hold.bare,
            ..q
        })
    }

    fn env(&self) -> Env {
        Env {
            kind: self.pic.header.kind,
            ctu_log2: self.pic.shape.ctu_log2,
            merge_most: MERGE_MOST,
        }
    }

    /// Chooses how coding tree block `column` of the row is coded, reconstructs it and keeps
    /// its bins for the stream.
    pub(crate) fn tree_block(&mut self, column: usize) {
        let log2 = self.pic.shape.ctu_log2;
        let at = [column << log2, self.row.top()];
        self.row.scratch.field = [[None; 16]; 2];
        let mut trials = std::mem::take(&mut self.row.scratch.trials);
        let mut contexts = self.row.contexts;
        let (_, bits) = self.decide(at, log2, &mut contexts, &mut trials);
        let before = std::mem::replace(&mut self.row.contexts, contexts);
        self.row.counted += bits;
        self.row.scratch.trials = trials;
        self.write(at, at, log2);
        self.row.bins.end();
        debug_assert!(
            {
                let mut counter = Counter::new(before);
                self.row.bins.give(column, &mut counter);
                (counter.contexts, counter.bits) == (contexts, bits)
            },
            "bits counted for other bins"
        );
    }

    /// Writes the block at `at` of the coding tree block at `origin` as it was chosen.
    fn write(&mut self, origin: [usize; 2], at: [usize; 2], log2: u32) {
        let [wide, high] = self.pic.shape.coded;
        let [x, y] = at;
        if x >= wide || y >= high {
            return;
        }
        let n = 1usize << log2;
        let inside = x + n <= wide && y + n <= high;
        let split = u32::from(self.row.cell(x as isize, y as isize).log2) < log2;
        if inside && log2 > MIN_LOG2 {
            let deeper = self.row.deeper(at, log2);
            syntax::split(&mut self.row.bins, deeper, split);
        }
        if split {
            for [dx, dy] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                self.write(origin, [x + dx * n / 2, y + dy * n / 2], log2 - 1);
            }
            return;
        }
        let z = place(x - origin[0], y - origin[1]);
        let cu = self.row.cus.get(z).copied().unwrap_or(Cu::NONE);
        let near = self.row.near(at);
        let env = self.env();
        let row = &mut *self.row;
        let [luma, cb, cr] = &row.levels;
        let levels = Levels {
            y: luma.get(z * 64..).unwrap_or_default(),
            c: [cb, cr].map(|c| c.get(z * 16..).unwrap_or_default()),
        };
        syntax::unit(&mut row.bins, &env, &near, &cu, &levels);
    }

    /// Chooses how the block at `at` is coded and reconstructs it; `contexts` go from what
    /// they are before it to what they are after. `trials` are lent for it and for each
    /// smaller size. Says what it costs, and its bits in [`crate::cabac::BIT`]s.
    fn decide(
        &mut self,
        at: [usize; 2],
        log2: u32,
        contexts: &mut Contexts,
        trials: &mut [[Trial; 2]],
    ) -> (u64, u64) {
        let [wide, high] = self.pic.shape.coded;
        let [x, y] = at;
        if x >= wide || y >= high {
            return (0, 0);
        }
        let n = 1usize << log2;
        let inside = x + n <= wide && y + n <= high;
        let Some((pair, smaller)) = trials.split_first_mut() else {
            return (0, 0);
        };
        let flag = (inside && log2 > MIN_LOG2).then(|| self.row.deeper(at, log2));
        let said = self.hold.said;
        let mut whole = u64::MAX;
        if inside {
            let block = Block {
                at,
                log2,
                contexts,
                flag,
            };
            self.whole(&block, pair);
            whole = pair[0].cost;
        }
        // Where even the worst 8x8 part of a prediction from another picture leaves under a
        // fifth of a quantiser's step a sample, the block's quarters aren't tried.
        let calm = u64::from(pair[0].worst) * 256 < 32 * self.lambda.motion;
        let skipped = inside && (settled(&pair[0]) || calm);
        if log2 > MIN_LOG2 && !skipped {
            let mut counter = Counter::new(*contexts);
            if let Some(deeper) = flag {
                syntax::split(&mut counter, deeper, true);
            }
            let mut parts = self.lambda.cost(0, counter.bits);
            let (mut after, mut bits) = (counter.contexts, counter.bits);
            for [dx, dy] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                if parts < whole {
                    let part = [x + dx * n / 2, y + dy * n / 2];
                    let (cost, more) = self.decide(part, log2 - 1, &mut after, smaller);
                    bits += more;
                    parts = parts.saturating_add(cost);
                }
            }
            if parts < whole {
                *contexts = after;
                return (parts, bits);
            }
        }
        self.hold.said = said;
        self.commit(at, &pair[0]);
        *contexts = pair[0].contexts;
        (whole, pair[0].bits)
    }

    /// Tries the ways to code `block` as one unit, and leaves the one that costs the least
    /// first in `pair`.
    fn whole(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) {
        pair[0].cost = u64::MAX;
        let kind = self.pic.header.kind;
        if kind != Kind::I {
            self.inter(block, pair);
        }
        if block.log2 <= 5 && !settled(&pair[0]) {
            self.intra(block, pair);
        }
    }

    /// Prices the trial second in `pair`, whose squared error is `error`, and puts it first if
    /// it costs less than the one there.
    fn price(&self, block: &Block<'_>, error: u64, pair: &mut [Trial; 2]) {
        let [best, trial] = pair;
        let hold = self.hold;
        let levels = trial.cu.cbf != [0; 3];
        trial.cu.qp = if hold.said || levels {
            hold.qp
        } else {
            hold.before
        };
        let says = hold.deltas && levels && !hold.said;
        trial.cu.delta = says.then(|| hold.qp as i8 - hold.before as i8);
        let mut counter = Counter::new(*block.contexts);
        if let Some(deeper) = block.flag {
            syntax::split(&mut counter, deeper, false);
        }
        let [luma, cb, cr] = &trial.levels;
        let levels = Levels {
            y: luma,
            c: [cb, cr],
        };
        let near = self.row.near(block.at);
        syntax::unit(&mut counter, &self.env(), &near, &trial.cu, &levels);
        trial.cost = self.lambda.cost(error, counter.bits);
        trial.contexts = counter.contexts;
        trial.bits = counter.bits;
        if trial.cost < best.cost {
            std::mem::swap(best, trial);
        }
    }

    /// The squared error of `recon`, a block's three planes, against the picture at `at`.
    fn error(&self, at: [usize; 2], n: usize, recon: &[Vec<u16>; 3]) -> u64 {
        let mut sum = 0;
        for (p, (plane, recon)) in self.pic.source.planes.iter().zip(recon).enumerate() {
            let shift = usize::from(p > 0);
            let (lines, n) = (plane.block(at.map(|v| v >> shift)), n >> shift);
            let recon = Lines::from(recon, n, [0; 2]);
            sum += T::squares(simd::level(), lines, recon, n);
        }
        sum
    }

    /// Makes `trial` the way the block at `at` is coded.
    fn commit(&mut self, at: [usize; 2], trial: &Trial) {
        let cu = trial.cu;
        self.hold.said |= cu.cbf != [0; 3];
        let n = 1usize << cu.log2;
        let ctu = (1usize << self.pic.shape.ctu_log2) - 1;
        let z = place(at[0] & ctu, at[1] & ctu);
        for (p, recon) in trial.recon.iter().enumerate() {
            let shift = usize::from(p > 0);
            self.row.put(p, at.map(|v| v >> shift), n >> shift, recon);
            let (from, count) = if p == 0 {
                (z * 64, n * n)
            } else {
                (z * 16, n * n / 4)
            };
            let to = self
                .row
                .levels
                .get_mut(p)
                .and_then(|l| l.get_mut(from..from + count));
            let levels = trial.levels.get(p).and_then(|l| l.get(..count));
            if let (Some(to), Some(levels), Some(1..)) = (to, levels, cu.cbf.get(p)) {
                to.copy_from_slice(levels);
            }
        }
        if let Some(slot) = self.row.cus.get_mut(z) {
            *slot = cu;
        }
        let cell = Cell {
            log2: cu.log2,
            intra: match cu.pred {
                Pred::Intra { luma, .. } => Some(luma),
                _ => None,
            },
            skip: matches!(cu.pred, Pred::Skip { .. }),
            coded: cu.cbf[0] != 0,
            qp: cu.qp,
            motion: cu.motion,
        };
        if n < 64 {
            self.row.set_cells(at, n, cell);
            return;
        }
        for (unit, [dx, dy]) in [[0, 0], [1, 0], [0, 1], [1, 1]].into_iter().enumerate() {
            let cell = Cell {
                coded: cu.cbf[0] >> unit & 1 != 0,
                ..cell
            };
            self.row
                .set_cells([at[0] + dx * 32, at[1] + dy * 32], 32, cell);
        }
    }
}
