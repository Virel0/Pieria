//! What is kept of each 8x8 block of a frame ([`Mi`]) for the blocks read after it, for
//! reconstruction, for the loop filter and for the next frame's motion vector prediction, and
//! the grid of them ([`Grid`]), a tile column after another so that each can be written apart.

use pieria_core::{Error, Limits};

use crate::util::at;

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
    /// `SubMvs`, by 4x4 block then by reference list; the last is `Mvs`.
    pub(crate) mv: [[Mv; 2]; 4],
}

impl Mi {
    /// Whether the block is predicted from another frame.
    #[inline]
    pub(crate) fn is_inter(&self) -> bool {
        self.ref_frame[0] > 0
    }
}

/// The blocks of one tile column: `width` to a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Column {
    /// `MiColStart` and `MiColEnd`.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) cells: Vec<Mi>,
}

impl Column {
    /// The block at (`row`, `col`), `col` counted across the frame.
    #[inline]
    pub(crate) fn get(&self, row: usize, col: usize) -> Option<&Mi> {
        let width = self.end - self.start;
        if col < self.start || col >= self.end {
            return None;
        }
        self.cells.get(row * width + col - self.start)
    }

    /// Writes `mi` to the `w` by `h` blocks from (`row`, `col`), as far as the column holds
    /// them.
    pub(crate) fn fill(&mut self, row: usize, col: usize, [w, h]: [usize; 2], mi: &Mi) {
        let width = self.end - self.start;
        let Some(x) = col.checked_sub(self.start) else {
            return;
        };
        let w = w.min(width.saturating_sub(x));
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
    /// A grid of `rows` by `cols` blocks in `1 << tile_cols_log2` tile columns, every block
    /// the default, within `limits`.
    pub(crate) fn new(
        [cols, rows]: [usize; 2],
        tile_cols_log2: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let bytes = (rows as u64)
            .saturating_mul(cols as u64)
            .saturating_mul(size_of::<Mi>() as u64);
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
                cells: vec![Mi::default(); rows * (end - start)],
            });
        }
        Ok(Self {
            rows,
            cols,
            columns,
            of_sb,
        })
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
        let run = self.column(col).and_then(|column| {
            let width = column.end - column.start;
            let from = row * width + col.checked_sub(column.start)?;
            column.cells.get(from..(row + 1) * width)
        });
        run.unwrap_or_default()
    }
}
