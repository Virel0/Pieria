//! A superblock of an inter frame searched on its own: `crate::search`'s fast search with
//! the choices of [`crate::Preset::LIVE`], block for block, on planes with borders and in
//! buffers the thread keeps.

mod between;
mod choice;

pub(crate) use between::{Back, Moves};

use super::motion::{self, Tried};
use super::planes::Frame;
use super::predict::Passes;
use super::sample::Sample;
use super::source::Square;
use super::trial::{Room, Tools};
use crate::coarse::Coarse;
use crate::frame::{
    ALLOW_HIGH_PRECISION_MV, Block, Grid, Mv, Node, SB4, Second, TileRect, inter_mode,
};
use crate::motion::{APART_LIMIT, Spot};
use crate::mvstack;
use crate::preset::Bounds;
use crate::search::retry::Retry;
use crate::search::{LIVE_REFINE, LIVE_WELL, candidate, vector};

/// A frame's sizes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dims {
    /// The frame's size in luma samples.
    pub(crate) width: usize,
    /// See `width`.
    pub(crate) height: usize,
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
}

/// What a thread works in, kept from one superblock and one frame to the next.
#[derive(Debug)]
pub(crate) struct Work<T> {
    passes: Passes,
    tried: Tried<T>,
    /// A block's predictions, by plane.
    preds: [Vec<T>; 3],
    /// Its reconstructions with their residuals.
    coded: [Vec<T>; 3],
    /// Its levels; zeros between blocks.
    levels: [Vec<i32>; 3],
    room: Room,
    /// Each frame's part of a prediction from two, and a block of luma predicted so nearly.
    wide: [Vec<i16>; 2],
    near: Vec<T>,
    /// The superblock's reconstruction, by plane: 64 × 64, then twice 32 × 32.
    pub(crate) samples: [Vec<T>; 3],
    /// The sums of absolute differences the superblocks searched whole were left with, in a
    /// frame predicted from one other.
    pub(crate) sad: u64,
}

impl<T: Sample> Default for Work<T> {
    fn default() -> Self {
        let side = |plane: usize, luma: usize| luma >> plane.min(1);
        let square = |luma: usize| {
            std::array::from_fn(|plane| vec![T::default(); side(plane, luma) * side(plane, luma)])
        };
        Self {
            passes: Passes::default(),
            tried: Tried::default(),
            preds: square(64),
            coded: square(32),
            levels: std::array::from_fn(|plane| vec![0; side(plane, 32) * side(plane, 32)]),
            room: Room::default(),
            wide: [vec![0; 64 * 64], vec![0; 64 * 64]],
            near: vec![T::default(); 64 * 64],
            samples: square(64),
            sad: 0,
        }
    }
}

/// Vectors to start a search from, in the order they were found.
#[derive(Debug, Clone, Copy, Default)]
struct Hints {
    mvs: [Mv; 24],
    count: usize,
}

impl Hints {
    fn of(mvs: &[Mv]) -> Self {
        let mut hints = Self::default();
        mvs.iter().for_each(|&mv| hints.push(mv));
        hints
    }

    fn all(&self) -> &[Mv] {
        self.mvs.get(..self.count).unwrap_or(&[])
    }

    /// Adds `mv`; past what a superblock's squares can hand down, nothing.
    fn push(&mut self, mv: Mv) {
        if let Some(slot) = self.mvs.get_mut(self.count) {
            *slot = mv;
            self.count += 1;
        }
    }

    /// Takes out the last vector, which is `mv`.
    fn pop(&mut self, mv: Mv) {
        if self.all().last() == Some(&mv) {
            self.count -= 1;
        }
    }
}

/// The search of one superblock.
pub(crate) struct Cell<'a, T> {
    /// The transforms and the quantizer.
    pub(crate) tools: Tools<'a>,
    /// The frame's sizes.
    pub(crate) dims: Dims,
    /// The tile the superblock lies in.
    pub(crate) tile: TileRect,
    /// The picture's superblock.
    pub(crate) source: &'a Square<T>,
    /// The frame before.
    pub(crate) reference: &'a Frame<T>,
    /// The small copies of its luma plane.
    pub(crate) coarse: &'a Coarse,
    /// The frame shown after this one, if it predicts from one.
    pub(crate) back: Option<Back<'a, T>>,
    /// What its blocks may start from.
    pub(crate) moves: Moves<'a>,
    /// Whether blocks may have coefficients.
    pub(crate) coefficients: bool,
    /// How near a prediction must come for a square to be coded whole.
    pub(crate) bounds: Bounds,
    /// The thread's buffers.
    pub(crate) work: &'a mut Work<T>,
}

/// A search in hand: its superblock's blocks so far.
struct Search<'a, 'b, T> {
    cell: &'b mut Cell<'a, T>,
    grid: Grid,
    /// The coarse search's vector for each quarter of the superblock.
    quarters: [Mv; 4],
    /// The same in the frame shown after.
    back_quarters: [Mv; 4],
    retries: Vec<Retry>,
}

impl<T: Sample> Cell<'_, T> {
    /// Decides and reconstructs the superblock at 4 × 4 block `r`, `c` as inter blocks,
    /// starting from the vectors `scouts`, its own first: its partition, its part of the
    /// grid and the blocks to try again as intra blocks, with its samples in the work's.
    pub(crate) fn search(
        &mut self,
        r: usize,
        c: usize,
        [scouts, back_scouts]: [&[Mv]; 2],
    ) -> (Node, Grid, Vec<Retry>) {
        let own = TileRect {
            row_start: r,
            row_end: (r + SB4).min(self.tile.row_end),
            col_start: c,
            col_end: (c + SB4).min(self.tile.col_end),
        };
        let grid = Grid::of_tile(self.dims.mi_cols, self.dims.mi_rows, own);
        // What lies past the frame's last blocks is zero, as a decoder has nothing there
        // and the small copies of the frame are made of all of it.
        if r + SB4 > self.dims.mi_rows || c + SB4 > self.dims.mi_cols {
            self.work
                .samples
                .iter_mut()
                .for_each(|plane| plane.fill(T::default()));
        }
        let mut starts = Hints::of(scouts);
        starts.push([0, 0]);
        let block = &self.source.means().quarter;
        // One vector to start from is the references' own: the small copies aren't asked.
        let alone = |scouts: &[Mv]| match scouts {
            [one] if self.back.is_some() => Some([*one; 4]),
            _ => None,
        };
        let quarters = alone(scouts)
            .unwrap_or_else(|| (self.coarse).quarters_of(block, (c * 4, r * 4), starts.all()));
        let back_quarters = match &self.back {
            Some(_) if alone(back_scouts).is_some() => alone(back_scouts).unwrap_or_default(),
            Some(back) => {
                let mut starts = Hints::of(back_scouts);
                starts.push([0, 0]);
                (back.coarse).quarters_of(block, (c * 4, r * 4), starts.all())
            }
            None => [[0, 0]; 4],
        };
        let two = self.back.is_some();
        let mut search = Search {
            cell: self,
            grid,
            quarters,
            back_quarters,
            retries: Vec::new(),
        };
        let node = match two {
            true => search.node_two(r, c, 4, &[Hints::of(scouts), Hints::of(back_scouts)]),
            false => search.node(r, c, 4, &Hints::of(scouts)),
        };
        (node, search.grid, search.retries)
    }
}

impl<T: Sample> Search<'_, '_, T> {
    /// Decides and reconstructs the square at `r`, `c`, `hints` being the vectors to start
    /// from.
    fn node(&mut self, r: usize, c: usize, bsl: u32, hints: &Hints) -> Node {
        let dims = self.cell.dims;
        if r >= dims.mi_rows || c >= dims.mi_cols {
            return Node::Outside;
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < dims.mi_rows && c + half < dims.mi_cols;
        if bsl > 1 && !whole {
            return self.split(r, c, bsl, hints);
        }
        let n = 4usize << bsl;
        let (x, y) = (c * 4, r * 4);
        let area = (n * n) as u64;
        // The quantizer's step in samples.
        let step = (self.cell.tools.quantizer.ac() as u64 / 8).max(1);
        let spot = Spot {
            x,
            y,
            n,
            frame: (dims.width, dims.height),
        };
        let grid = &self.grid;
        let written = |r, c| grid.entry(r, c).written;
        let at = (r, c, bsl);
        let stack = mvstack::find_in(grid, written, self.cell.tile, at, ALLOW_HIGH_PRECISION_MV);
        let origin = match stack.found {
            0 => hints.all().first().copied().unwrap_or([0, 0]),
            _ => stack.pred(inter_mode::NEWMV, 0),
        };
        let mut starts = Hints::of(&[origin]);
        hints.all().iter().for_each(|&mv| starts.push(mv));
        [stack.mv(1), [0, 0]]
            .into_iter()
            .for_each(|mv| starts.push(mv));
        let work = (self.cell.tools.lambda.sqrt(), area * step / 16);
        let [reference, ..] = &self.cell.reference.planes;
        let source = self.cell.source.from(0, x, y);
        let from = (starts.all(), origin);
        let (mv, sad) = motion::search(reference, source, &spot, from, work, APART_LIMIT);
        if bsl == 4 {
            self.cell.work.sad += sad;
        }
        if bsl > 1 && self.splits(&spot, mv, sad, step) {
            return self.split(r, c, bsl, &Hints::of(&[mv]));
        }
        // The refinement leaves its prediction for the vector it settles on.
        let (mv, luma) = if sad * LIVE_REFINE > area * step {
            let room = (&mut self.cell.work.tried, &mut self.cell.work.passes);
            motion::refine(reference, source, &spot, (mv, origin), work.0, room)
        } else {
            (mv, false)
        };
        let candidate = candidate(&stack, origin, mv);
        // Predicted well enough, the block goes without residual, its transform not tried.
        let well = sad * LIVE_WELL <= area * step;
        let choice = self.evaluate(&candidate, Second::default(), (x, y, bsl), (!well, luma));
        if bsl < 4 && !choice.skip && sad > area * step {
            let cost = choice.cost;
            self.retries.push(Retry { r, c, cost });
        }
        self.apply(r, c, bsl, &choice)
    }

    /// Whether the square `spot`, predicted by `mv` with the sum of absolute differences
    /// `sad`, is split.
    fn splits(&self, spot: &Spot, mv: Mv, sad: u64, step: u64) -> bool {
        let area = (spot.n * spot.n) as u64;
        let bounds = self.cell.bounds;
        if spot.n == 64 {
            return sad * bounds.whole_64 > area * step;
        }
        if sad * bounds.whole <= area * step {
            return false;
        }
        let half = spot.n / 2;
        let to = (
            (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3)),
            (mv[1] & 4 != 0, mv[0] & 4 != 0),
        );
        let [reference, ..] = &self.cell.reference.planes;
        let worst = [(0, 0), (half, 0), (0, half), (half, half)]
            .into_iter()
            .map(|(ox, oy)| {
                let (x, y) = (spot.x + ox, spot.y + oy);
                let source = self.cell.source.from(0, x, y);
                motion::sad(reference, source, (x, y, half), to, u64::MAX)
            })
            .max()
            .unwrap_or(0);
        spot.n == 32 || worst * 8 > sad * 3
    }

    /// The square at `r`, `c` as four quarters, each starting from `hints` and from the
    /// vectors of the quarters before it.
    fn split(&mut self, r: usize, c: usize, bsl: u32, hints: &Hints) -> Node {
        let half = 1usize << (bsl - 1);
        let mut hints = *hints;
        let places = [(r, c), (r, c + half), (r + half, c), (r + half, c + half)];
        let mut k = 0;
        let quarters = places.map(|(qr, qc)| {
            // A quarter of a superblock starts from the coarse search's vector for it too.
            let own = self.quarters.get(k).copied();
            let own = own.filter(|mv| bsl == 4 && !hints.all().contains(mv));
            k += 1;
            own.into_iter().for_each(|mv| hints.push(mv));
            let node = self.node(qr, qc, bsl - 1, &hints);
            own.into_iter().for_each(|mv| hints.pop(mv));
            if let Some(mv) = vector(&node).filter(|mv| !hints.all().contains(mv)) {
                hints.push(mv);
            }
            node
        });
        match self.joined(r, c, bsl, &quarters) {
            Some(whole) => whole,
            None => Node::Split(Box::new(quarters)),
        }
    }

    /// The square at `r`, `c` as one block, where its four `quarters` are whole blocks
    /// predicted alike without residual.
    fn joined(&mut self, r: usize, c: usize, bsl: u32, quarters: &[Node; 4]) -> Option<Node> {
        let part = |node: &Node| match node {
            Node::Block(b) if b.skip && b.bsl + 1 == bsl => b.inter.map(|i| (i, b.second)),
            _ => None,
        };
        let [first, rest @ ..] = quarters;
        let (inter, second) = part(first)?;
        if !rest.iter().all(|q| part(q) == Some((inter, second))) {
            return None;
        }
        let block = Block {
            r,
            c,
            bsl,
            y_mode: inter.mode,
            skip: true,
            inter: Some(inter),
            second,
            ..Block::default()
        };
        self.grid.store(&block);
        Some(Node::Block(Box::new(block)))
    }
}
