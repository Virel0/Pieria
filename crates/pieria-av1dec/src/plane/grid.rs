//! A value for each block of a picture ([`Grid`]), and how those of the frame's 4x4 blocks are
//! held ([`Cell`]).

use pieria_core::{Error, Limits};

use crate::frame::Mi;
use crate::pool::Pool;
use crate::restore::LrUnit;

/// A value for each block of a picture, in a grid `width` blocks across. Its rows are held in
/// bands of [`BAND`], each an allocation of its own, so that a large picture's grid stays
/// within the limit on one allocation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid<T: Value> {
    bands: Vec<Vec<T::Cell>>,
    /// The values the bands' cells name.
    kept: Kept<T>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The place of its first value, across and down: a grid may hold a part of the picture.
    left: usize,
    top: usize,
}

/// How many rows of a grid one allocation holds.
pub(super) const BAND: usize = 64;

/// What a [`Grid`] holds values of.
pub(crate) trait Value: Copy + Default {
    /// What the grid has at each place: the value, or which of those it keeps it is.
    type Cell: Copy + Default + std::fmt::Debug;

    /// The value of a cell.
    fn of(cell: &Self::Cell, kept: &Kept<Self>) -> Self;

    /// Changes the value of a cell.
    fn change(cell: &mut Self::Cell, kept: &mut Kept<Self>, f: impl Fn(&mut Self));

    /// A band of `len` cells of the default value.
    fn band(len: usize, pool: &Pool<Self>) -> Vec<Self::Cell>;

    /// Lets go a band.
    fn put(band: Vec<Self::Cell>, pool: &Pool<Self>);
}

macro_rules! held_in_place {
    ($($of:ty),*) => {
        $(impl Value for $of {
            type Cell = Self;

            #[inline(always)]
            fn of(cell: &Self, _: &Kept<Self>) -> Self {
                *cell
            }

            #[inline(always)]
            fn change(cell: &mut Self, _: &mut Kept<Self>, f: impl Fn(&mut Self)) {
                f(cell);
            }

            fn band(len: usize, pool: &Pool<Self>) -> Vec<Self> {
                pool.take(len)
            }

            fn put(band: Vec<Self>, pool: &Pool<Self>) {
                pool.put(band);
            }
        })*
    };
}
held_in_place!(i8, LrUnit);
#[cfg(test)]
held_in_place!(u16);

/// What a frame's grid has at a 4x4 block: the transform sizes, which may differ from one to
/// the next, and which of the values kept has the rest, all of it the block's they are in.
/// Those are a few thousand in most frames, for more than a hundred thousand 4x4 blocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Cell {
    /// Counted from 1, 0 being the default value's.
    block: u32,
    /// [`Mi::inter_tx_size`].
    pub(crate) inter_tx_size: u8,
    /// [`Mi::lf_tx`].
    pub(crate) lf_tx: [u8; 3],
}

impl Cell {
    /// Whether the value kept for this cell is the one kept for `other`.
    #[inline(always)]
    pub(crate) fn is_with(&self, other: &Self) -> bool {
        self.block == other.block
    }
}

impl Value for Mi {
    type Cell = Cell;

    #[inline(always)]
    fn of(cell: &Cell, kept: &Kept<Self>) -> Self {
        Self {
            inter_tx_size: cell.inter_tx_size,
            lf_tx: cell.lf_tx,
            ..*kept.get(cell)
        }
    }

    fn change(cell: &mut Cell, kept: &mut Kept<Self>, f: impl Fn(&mut Self)) {
        let mut value = Self::of(cell, kept);
        f(&mut value);
        (cell.inter_tx_size, cell.lf_tx) = (value.inter_tx_size, value.lf_tx);
        (value.inter_tx_size, value.lf_tx) = (0, [0; 3]);
        if value != *kept.get(cell) {
            cell.block = kept.add(value);
        }
    }

    fn band(len: usize, pool: &Pool<Self>) -> Vec<Cell> {
        pool.take_cells(len)
    }

    fn put(band: Vec<Cell>, pool: &Pool<Self>) {
        pool.put_cells(band);
    }
}

/// How many values one allocation of [`Kept`] holds.
const RUN: usize = 4096;

/// The values a grid's cells name, in runs of [`RUN`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Kept<T> {
    runs: Vec<Vec<T>>,
    none: T,
}

impl Kept<Mi> {
    /// The value `cell` names, but for what the cell itself has.
    #[inline(always)]
    pub(crate) fn get(&self, cell: &Cell) -> &Mi {
        let at = (cell.block as usize).wrapping_sub(1);
        let run = self.runs.get(at / RUN);
        run.and_then(|run| run.get(at % RUN)).unwrap_or(&self.none)
    }

    /// Keeps `value`, and gives its number. A run grows as it fills, to twice what it holds at
    /// most: a frame may have thousands of tiles of a few blocks, each with a run of its own.
    #[inline]
    fn add(&mut self, value: Mi) -> u32 {
        match self.runs.last_mut() {
            Some(run) if run.len() < RUN => run.push(value),
            _ => {
                self.runs.push(vec![value]);
            }
        }
        let last = self.runs.last().map_or(0, Vec::len);
        ((self.runs.len() - 1) * RUN + last) as u32
    }
}

impl Grid<Mi> {
    /// Sets the 4x4 blocks from (`x`, `y`), `w` by `h` of them, to `value`. If `split`, their
    /// luma transform sizes are the ones that are there.
    #[inline]
    pub(crate) fn place(&mut self, [x, y]: [usize; 2], [w, h]: [usize; 2], value: Mi, split: bool) {
        let cell = Cell {
            block: self.kept.add(value),
            inter_tx_size: value.inter_tx_size,
            lf_tx: value.lf_tx,
        };
        for row in y..(y + h).min(self.top + self.height) {
            let (cells, _) = self.part_mut(x, row, w);
            if split {
                for to in cells {
                    let size = to.inter_tx_size;
                    *to = cell;
                    (to.inter_tx_size, to.lf_tx[0]) = (size, size);
                }
            } else {
                cells.fill(cell);
            }
        }
    }

    /// Sets [`Mi::inter_tx_size`] of the `w` by `h` blocks from (`x`, `y`).
    #[inline]
    pub(crate) fn set_inter_tx(&mut self, at: [usize; 2], size: [usize; 2], tx: u8) {
        self.cells(at, size, [0, 0], |cell, _| cell.inter_tx_size = tx);
    }

    /// Sets the size of either plane of chroma in [`Mi::lf_tx`] for `w` by `h` blocks of
    /// theirs from the luma block (`x`, `y`) on.
    #[inline]
    pub(crate) fn set_chroma_tx(
        &mut self,
        at: [usize; 2],
        size: [usize; 2],
        sub: [usize; 2],
        tx: u8,
    ) {
        self.cells(at, size, sub, |cell, _| {
            [_, cell.lf_tx[1], cell.lf_tx[2]] = [0, tx, tx];
        });
    }

    /// Takes the blocks of `from`, a part of the picture, whose bands go to `pool`.
    pub(crate) fn take_from(&mut self, mut from: Self, pool: &Pool<Mi>) {
        let before = (self.kept.runs.len() * RUN) as u32;
        self.kept.runs.append(&mut from.kept.runs);
        for y in from.top..from.top + from.height {
            let (cells, _) = self.part_mut(from.left, y, from.width);
            for (to, cell) in cells.iter_mut().zip(from.row(y)) {
                *to = *cell;
                if to.block != 0 {
                    to.block += before;
                }
            }
        }
        from.release(usize::MAX, pool);
    }

    /// The values its cells name.
    pub(crate) fn kept(&self) -> &Kept<Mi> {
        &self.kept
    }

    /// The cell of block (`x`, `y`), the default outside the grid.
    #[inline]
    pub(crate) fn cell(&self, x: usize, y: usize) -> Cell {
        self.held(x, y).copied().unwrap_or_default()
    }
}

impl<T: Value> Grid<T> {
    /// Whether a grid of `width` by `height` values is within `limits`.
    pub(crate) fn fits(width: usize, height: usize, limits: &Limits) -> Result<(), Error> {
        let count = (width as u64).saturating_mul(height as u64);
        limits.elements(count, 0)?;
        let band = (width as u64).saturating_mul(BAND as u64);
        limits.allocation(band.saturating_mul(size_of::<T::Cell>() as u64), 0)?;
        Ok(())
    }

    /// A grid of `width` by `height` default values, within `limits`.
    pub(crate) fn new(width: usize, height: usize, limits: &Limits) -> Result<Self, Error> {
        Self::fits(width, height, limits)?;
        let bands = (0..height.div_ceil(BAND))
            .map(|i| vec![T::Cell::default(); width * BAND.min(height - i * BAND)])
            .collect();
        Ok(Self {
            bands,
            kept: Kept::default(),
            width,
            height,
            left: 0,
            top: 0,
        })
    }

    /// [`Grid::new`] with its bands from `pool`, where [`Grid::release`] puts default values.
    pub(crate) fn pooled(
        width: usize,
        height: usize,
        limits: &Limits,
        pool: &Pool<T>,
    ) -> Result<Self, Error> {
        Self::fits(width, height, limits)?;
        let bands =
            (0..height.div_ceil(BAND)).map(|i| T::band(width * BAND.min(height - i * BAND), pool));
        Ok(Self {
            bands: bands.collect(),
            kept: Kept::default(),
            width,
            height,
            left: 0,
            top: 0,
        })
    }

    /// Lets go the bands whose rows all lie before `row`, which nobody reads any more, to
    /// `pool`.
    pub(crate) fn release(&mut self, row: usize, pool: &Pool<T>) {
        let whole = row
            .saturating_sub(self.top)
            .min(self.height.next_multiple_of(BAND))
            / BAND;
        for band in self.bands.iter_mut().take(whole) {
            // Here and not as the band is taken again: that is by a thread reading a frame's
            // tiles, which the frame after it waits for.
            let mut band = std::mem::take(band);
            band.fill(T::Cell::default());
            T::put(band, pool);
        }
    }

    /// The grid with its first value at (`left`, `top`).
    pub(crate) fn starting_at(self, left: usize, top: usize) -> Self {
        Self { left, top, ..self }
    }

    /// Changes each value that `from` holds too, by the value there.
    pub(crate) fn copy_from(&mut self, from: &Self, f: impl Fn(&mut T, &T)) {
        for y in from.top..from.top + from.height {
            let (cells, kept) = self.part_mut(from.left, y, from.width);
            for (to, cell) in cells.iter_mut().zip(from.row(y)) {
                let value = T::of(cell, &from.kept);
                T::change(to, kept, |to| f(to, &value));
            }
        }
    }

    /// The cells the grid holds of the `w` of row `y` from `x`, none if `x` lies before its
    /// first: a block starts in the tile that holds it. And the values kept.
    #[inline]
    fn part_mut(&mut self, x: usize, y: usize, w: usize) -> (&mut [T::Cell], &mut Kept<T>) {
        let (Some(x), Some(y)) = (x.checked_sub(self.left), y.checked_sub(self.top)) else {
            return (&mut [], &mut self.kept);
        };
        let at = (y % BAND) * self.width;
        let x1 = (x + w).min(self.width);
        let band = self.bands.get_mut(y / BAND);
        let cells = band.and_then(|band| band.get_mut(at + x.min(x1)..at + x1));
        (cells.unwrap_or_default(), &mut self.kept)
    }

    /// The cell of block (`x`, `y`), none outside the grid.
    #[inline]
    fn held(&self, x: usize, y: usize) -> Option<&T::Cell> {
        // A place before the first wraps to one past the last.
        let (x, y) = (x.wrapping_sub(self.left), y.wrapping_sub(self.top));
        if x >= self.width {
            return None;
        }
        let band = self.bands.get(y / BAND)?;
        band.get((y % BAND) * self.width + x)
    }

    /// The value of block (`x`, `y`), the default outside the grid.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        self.held(x, y)
            .map_or_else(T::default, |cell| T::of(cell, &self.kept))
    }

    /// The cells of row `y`; none outside the grid.
    #[inline]
    pub(crate) fn row(&self, y: usize) -> &[T::Cell] {
        let y = y.wrapping_sub(self.top);
        let at = (y % BAND) * self.width;
        let band = self.bands.get(y / BAND);
        band.and_then(|band| band.get(at..at + self.width))
            .unwrap_or_default()
    }

    /// Changes each value of the `w` by `h` blocks from (`x`, `y`) that the grid holds.
    #[inline]
    pub(crate) fn each(&mut self, x: usize, y: usize, w: usize, h: usize, f: impl Fn(&mut T)) {
        for row in y..(y + h).min(self.top + self.height) {
            let (cells, kept) = self.part_mut(x, row, w);
            for cell in cells {
                T::change(cell, kept, &f);
            }
        }
    }

    /// Changes each value of `w` by `h` blocks from (`x`, `y`) that lie `1 << sub` blocks from
    /// one to the next, across and down: those a subsampled plane's blocks are held at.
    #[cfg(test)]
    pub(crate) fn spread(
        &mut self,
        at: [usize; 2],
        size: [usize; 2],
        sub: [usize; 2],
        f: impl Fn(&mut T),
    ) {
        self.cells(at, size, sub, |cell, kept| T::change(cell, kept, &f));
    }

    /// Runs `f` for the cells [`Grid::spread`] is about.
    #[inline]
    fn cells(
        &mut self,
        [x, y]: [usize; 2],
        [w, h]: [usize; 2],
        sub: [usize; 2],
        f: impl Fn(&mut T::Cell, &mut Kept<T>),
    ) {
        for row in (y..y + (h << sub[1])).step_by(1 << sub[1]) {
            let (cells, kept) = self.part_mut(x, row, w << sub[0]);
            for cell in cells.iter_mut().step_by(1 << sub[0]) {
                f(cell, kept);
            }
        }
    }
}

#[cfg(test)]
mod tests;
