//! What is kept of each 8x8 block of a frame ([`Mi`]) for the blocks read after it, for
//! reconstruction, for the loop filter and for the next frame's motion vector prediction, and
//! the grid of them ([`Grid`]), a tile column after another so that each can be written apart.

use std::sync::OnceLock;

use pieria_core::{Error, Limits};

use crate::tile::BLOCK_8X8;
use crate::util::{at, put};

/// A motion vector: its row, then its column, in eighths of a sample.
pub(crate) type Mv = [i16; 2];

/// What the specification's per-block arrays hold for one 8x8 block (`MiSizes`, `YModes`,
/// `RefFrames` and the rest).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Mi {
    /// `MiSizes`.
    pub(crate) size: u8,
    /// `YModes`: an intra mode, or 10 to 13 for the inter modes.
    pub(crate) y_mode: u8,
    /// `uv_mode`, of an intra block.
    pub(crate) uv_mode: u8,
    /// `TxSizes`.
    pub(crate) tx_size: u8,
    /// `Skips`.
    pub(crate) skip: bool,
    /// `SegmentIds`.
    pub(crate) segment_id: u8,
    /// `InterpFilters`.
    pub(crate) interp_filter: u8,
    /// The level its edges are filtered by (8.8.4).
    pub(crate) level: u8,
    /// `RefFrames`: 0 for intra, -1 for none.
    pub(crate) ref_frame: [i8; 2],
    /// `SubModes`, of an intra block.
    pub(crate) sub_modes: [u8; 4],
    /// `Mvs`: the motion vectors of its last 4x4 block, by reference list. Those of the others
    /// are its [`SubMvs`].
    pub(crate) mv: [Mv; 2],
}

/// `SubMvs` of a block smaller than 8 by 8, by 4x4 block then by reference list. They are kept apart
/// from [`Mi`], as few blocks need them.
pub(crate) type SubMvs = [[Mv; 2]; 4];

impl Mi {
    /// Whether the block is predicted from another frame.
    #[inline]
    pub(crate) fn is_inter(&self) -> bool {
        self.ref_frame[0] > 0
    }
}

impl Mi {
    /// Its motion vectors, as the blocks around it and the next frame's are predicted from them.
    #[inline]
    pub(crate) fn moved(&self) -> Moved {
        Moved {
            ref_frame: self.ref_frame,
            mv: self.mv,
        }
    }
}

/// The frames an 8x8 block is predicted from and its motion vectors: `RefFrames` and `Mvs`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Moved {
    pub(crate) ref_frame: [i8; 2],
    pub(crate) mv: [Mv; 2],
}

/// `PrevRefFrames` and `PrevMvs` for the next frame, handed on a row of superblocks at a time as
/// the frame's symbols are read, to a thread that may be reading the next's already.
#[derive(Debug)]
pub(crate) struct Motion {
    /// `MiRows` and `MiCols`.
    pub(crate) size: [usize; 2],
    /// The blocks of each row of superblocks, a row of them after another.
    rows: Vec<OnceLock<Vec<Moved>>>,
}

impl Motion {
    /// That of a frame of `size` none of whose rows is read yet.
    pub(crate) fn new(size: [usize; 2]) -> Self {
        let rows = size[0].div_ceil(8);
        Self {
            size,
            rows: std::iter::repeat_with(OnceLock::new).take(rows).collect(),
        }
    }

    /// Hands on row `sb_row` of superblocks of `grid`.
    pub(crate) fn give(&self, sb_row: usize, grid: &Grid) {
        let mut moved = Vec::with_capacity(8 * grid.cols);
        for row in (sb_row * 8..grid.rows).take(8) {
            for column in &grid.columns {
                moved.extend(grid.run(row, column.start).iter().map(Mi::moved));
            }
        }
        if let Some(row) = self.rows.get(sb_row) {
            row.get_or_init(|| moved);
        }
    }

    /// Hands on every row not handed on yet, without blocks.
    pub(crate) fn finish(&self) {
        for row in &self.rows {
            row.get_or_init(Vec::new);
        }
    }

    /// The block at (`row`, `col`), once its row is handed on.
    #[inline]
    pub(crate) fn get(&self, row: usize, col: usize) -> Option<Moved> {
        let blocks = self.rows.get(row >> 3)?.wait();
        blocks.get((row & 7) * self.size[1] + col).copied()
    }
}

/// The blocks of one tile column: `width` to a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Column {
    /// `MiColStart` and `MiColEnd`.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The row of blocks `cells` start with: 0, or that of the row of superblocks held.
    first: usize,
    cells: Vec<Mi>,
    /// The motion vectors of the blocks of `cells` smaller than 8 by 8; of the others, whatever was
    /// there.
    split: Vec<SubMvs>,
    /// The rows of blocks above those, if they aren't the frame's first.
    above: Rows,
}

/// The last rows of blocks of a row of superblocks, by which the one below is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rows {
    /// [`ABOVE`] rows of blocks.
    cells: Vec<Mi>,
    /// The motion vectors of the last row's blocks smaller than 8 by 8.
    split: Vec<SubMvs>,
}

/// How many rows of blocks above a row of superblocks its symbols are read by: motion vectors are
/// predicted from up to three rows above a block.
const ABOVE: usize = 3;

impl Column {
    /// The block at (`row`, `col`), `col` counted across the frame.
    #[inline]
    pub(crate) fn get(&self, row: usize, col: usize) -> Option<&Mi> {
        let width = self.end - self.start;
        if col < self.start || col >= self.end {
            return None;
        }
        match row.checked_sub(self.first) {
            Some(row) => self.cells.get(row * width + col - self.start),
            None => {
                let row = (row + ABOVE).checked_sub(self.first)?;
                self.above.cells.get(row * width + col - self.start)
            }
        }
    }

    /// The motion vectors of the 4x4 blocks of `mi`, which [`Column::get`] gave for (`row`, `col`):
    /// of a block of the rows held, or of the row above them.
    #[inline]
    pub(crate) fn sub_mvs(&self, row: usize, col: usize, mi: &Mi) -> SubMvs {
        if usize::from(mi.size) >= BLOCK_8X8 {
            return [mi.mv; 4];
        }
        let Some(x) = col.checked_sub(self.start) else {
            return [mi.mv; 4];
        };
        let found = match row.checked_sub(self.first) {
            Some(row) => self.split.get(row * (self.end - self.start) + x),
            None => self.above.split.get(x),
        };
        found.copied().unwrap_or([mi.mv; 4])
    }

    /// Copies the rows of blocks the row of superblocks below is read by into `below`.
    pub(crate) fn keep_last(&self, below: &mut Rows) {
        let width = self.end - self.start;
        let from = self.cells.len().saturating_sub(ABOVE * width);
        below.cells.clear();
        let last = self.cells.get(from..).unwrap_or_default();
        below.cells.extend_from_slice(last);
        let from = self.split.len().saturating_sub(width);
        below.split.clear();
        let last = self.split.get(from..).unwrap_or_default();
        below.split.extend_from_slice(last);
    }

    /// Makes room for the row of superblocks `sb_row`, whose rows above are `above`.
    pub(crate) fn start_row(&mut self, sb_row: usize, above: &mut Rows) {
        self.first = sb_row * 8;
        self.cells.fill(Mi::default());
        std::mem::swap(&mut self.above, above);
    }

    /// Writes `mi`, whose 4x4 blocks have the motion vectors `sub`, to the `w` by `h` blocks from
    /// (`row`, `col`), as far as the column holds them.
    pub(crate) fn fill(
        &mut self,
        [row, col]: [usize; 2],
        [w, h]: [usize; 2],
        mi: &Mi,
        sub: &SubMvs,
    ) {
        let width = self.end - self.start;
        let Some(x) = col.checked_sub(self.start) else {
            return;
        };
        let w = w.min(width.saturating_sub(x));
        let row = row.saturating_sub(self.first);
        if usize::from(mi.size) < BLOCK_8X8 && w > 0 {
            put(&mut self.split, row * width + x, *sub);
        }
        for cells in self.cells.chunks_exact_mut(width.max(1)).skip(row).take(h) {
            if let Some(cells) = cells.get_mut(x..x + w) {
                cells.fill(*mi);
            }
        }
    }
}

/// The blocks of a frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Grid {
    /// `MiRows` and `MiCols`.
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) columns: Vec<Column>,
    /// Which tile column each column of superblocks is in.
    of_sb: Vec<u8>,
}

/// `get_tile_offset( tileNum, mis, tileSzLog2 )` (6.4.1).
pub(crate) fn tile_offset(tile: usize, mis: usize, log2: u32) -> usize {
    let sbs = mis.div_ceil(8);
    (((tile * sbs) >> log2) << 3).min(mis)
}

impl Grid {
    /// A grid of `rows` by `cols` blocks in `1 << tile_cols_log2` tile columns, with room for
    /// `held` of the rows at a time, every block the default, within `limits`.
    pub(crate) fn new(
        held: usize,
        [cols, rows]: [usize; 2],
        tile_cols_log2: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let bytes = (held as u64)
            .saturating_mul(cols as u64)
            .saturating_mul((size_of::<Mi>() + size_of::<SubMvs>()) as u64);
        limits.allocation(bytes, 0)?;
        let mut of_sb = vec![0u8; cols.div_ceil(8)];
        let mut columns = Vec::new();
        for tile in 0..1usize << tile_cols_log2.min(6) {
            let start = tile_offset(tile, cols, tile_cols_log2);
            let end = tile_offset(tile + 1, cols, tile_cols_log2);
            if let Some(sbs) = of_sb.get_mut(start / 8..end.div_ceil(8)) {
                sbs.fill(tile as u8);
            }
            columns.push(Column {
                start,
                end,
                first: 0,
                cells: vec![Mi::default(); held * (end - start)],
                split: vec![SubMvs::default(); held * (end - start)],
                above: Rows::default(),
            });
        }
        Ok(Self {
            rows,
            cols,
            columns,
            of_sb,
        })
    }

    /// Whether `other` has its size, its tile columns and as many rows held.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        let held = |c: &Column| (c.start, c.end, c.cells.len());
        let columns = self.columns.iter().map(held);
        [self.rows, self.cols] == [other.rows, other.cols]
            && columns.eq(other.columns.iter().map(held))
    }

    /// Every block held.
    pub(crate) fn blocks(&self) -> impl Iterator<Item = &Mi> {
        let rows = |column: &Column| {
            let width = column.end - column.start;
            (self.rows.saturating_sub(column.first)) * width
        };
        let columns = self.columns.iter();
        columns.flat_map(move |column| column.cells.iter().take(rows(column)))
    }

    /// The tile column block column `col` is in.
    #[inline]
    pub(crate) fn column(&self, col: usize) -> Option<&Column> {
        self.columns.get(usize::from(at(&self.of_sb, col >> 3)))
    }

    /// The block at (`row`, `col`), if the frame has it.
    #[inline]
    pub(crate) fn get(&self, row: usize, col: usize) -> Option<&Mi> {
        self.column(col)?.get(row, col)
    }

    /// The blocks from (`row`, `col`) to the end of the row of their tile column; none
    /// outside the frame.
    #[inline]
    pub(crate) fn run(&self, row: usize, col: usize) -> &[Mi] {
        let run = self.column(col).filter(|_| row < self.rows);
        let run = run.and_then(|column| {
            let width = column.end - column.start;
            let row = row.checked_sub(column.first)?;
            let from = row * width + col.checked_sub(column.start)?;
            column.cells.get(from..(row + 1) * width)
        });
        run.unwrap_or_default()
    }
}
