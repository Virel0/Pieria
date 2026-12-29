//! Tiles read by a worker thread ([`Reader`]), a row of superblocks at a time, each handed to the
//! thread that reconstructs it as soon as it is read. The next frame may start before all of
//! them are read where nothing it needs waits for the last: its probabilities don't adapt to
//! this one's symbols and no segmentation map passes between them. What it takes from this
//! one's blocks, their motion vectors, comes a row at a time ([`Motion`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits};
use pieria_headers::vp9::FrameHeader;

use super::frame::FromData;
use crate::boolean::BoolDecoder;
use crate::compressed::Modes;
use crate::grid::{Grid, Motion, Rows as LastRows, tile_offset};
use crate::probs::{Counts, Probs};
use crate::tape::Tape;
use crate::tile::tokens::TokenCache;
use crate::tile::{Above, Block, FrameCtx, Left, Tile};
use crate::tools::Tools;

/// The most bytes of tape a superblock leaves: 1.5 coefficients of 4 bytes a sample, and 2 bytes
/// for each transform block of 4 by 4 samples.
const TAPE_OF_SB: u64 = 4096 * 6 + 256 * 3;

/// What is counted while frames are read on other threads.
#[derive(Debug, Default)]
pub(crate) struct Counted {
    /// The tiles whose symbols ran past their data.
    pub(crate) overrun: AtomicU64,
    pub(crate) tools: Mutex<Tools>,
}

/// A frame's tiles as coded, with all that reading them takes.
#[derive(Debug)]
pub(crate) struct Coded {
    /// The data of each tile, a row of them after another; none for one without blocks.
    tiles: Vec<Option<Vec<u8>>>,
    modes: Modes,
    probs: Probs,
    /// The motion vectors of the frame before, where this one's are predicted from them, and
    /// where this one's go.
    prev: Option<Arc<Motion>>,
    motion: Arc<Motion>,
    counted: Arc<Counted>,
}

impl Coded {
    /// The tiles in `data` of the frame `h`, whose blocks go to `grid`; refused where one can't
    /// start, or a row of superblocks may leave more than `limits` allow.
    pub(super) fn new(
        data: &[u8],
        h: &FrameHeader,
        grid: &Grid,
        (modes, probs): (Modes, Probs),
        (prev, motion): (Option<Arc<Motion>>, Arc<Motion>),
        (limits, counted): (&Limits, &Arc<Counted>),
    ) -> Result<Self, Error> {
        limits.allocation(grid.cols.div_ceil(8) as u64 * TAPE_OF_SB, 0)?;
        let rows_log2 = u32::from(h.tile_rows_log2);
        let tile_rows = 1usize << rows_log2;
        let mut from = FromData {
            compressed: &[],
            tiles: data,
        };
        let mut tiles = Vec::new();
        for tile_row in 0..tile_rows {
            let none = tile_offset(tile_row, grid.rows, rows_log2)
                == tile_offset(tile_row + 1, grid.rows, rows_log2);
            for (i, cells) in grid.columns.iter().enumerate() {
                let last = tile_row == tile_rows - 1 && i == grid.columns.len() - 1;
                let tile = from.cut(last)?;
                tiles.push(if none || cells.start == cells.end {
                    None
                } else {
                    BoolDecoder::new(tile)?;
                    Some(tile.to_vec())
                });
            }
        }
        Ok(Self {
            tiles,
            modes,
            probs,
            prev,
            motion,
            counted: Arc::clone(counted),
        })
    }

    /// Starts reading the tiles of the frame `h`, of `grid`'s size.
    pub(super) fn read<'a>(&'a self, h: &'a FrameHeader, grid: &Grid) -> Reading<'a> {
        let f = FrameCtx::new(
            h,
            (self.modes, &self.probs),
            [grid.rows, grid.cols],
            (self.prev.as_deref(), &[]),
        );
        let columns = grid.columns.iter().map(|cells| Side {
            d: None,
            above: Above::new(cells.end - cells.start, f.sub_x),
            last: LastRows::default(),
            cache: TokenCache::default(),
        });
        Reading {
            coded: self,
            f,
            columns: columns.collect(),
            counts: Box::default(),
        }
    }
}

/// What reading a tile column keeps from row to row.
struct Side<'a> {
    /// What reads the tile the last row was in.
    d: Option<BoolDecoder<'a>>,
    above: Above,
    /// The blocks of the last row the next one's are read by.
    last: LastRows,
    cache: TokenCache,
}

/// The work of reading a frame's symbols, on whichever thread takes it.
pub(crate) struct Reader {
    pub(super) h: FrameHeader,
    pub(super) coded: Box<Coded>,
    /// The shape of the frame's grid, holding one row of superblocks.
    pub(super) grid: Grid,
    pub(super) scaled: [bool; 3],
    /// Where the rows to read into come from.
    pub(super) rows: Rows,
}

impl Reader {
    /// Reads every row of the frame, each sent to `to` as it is read. Every row is read even if no one takes them, as the frame after
    /// needs their motion vectors.
    pub(super) fn run(&self, to: &SyncSender<Row>) {
        let mut reading = self.coded.read(&self.h, &self.grid);
        for sb_row in 0..self.grid.rows.div_ceil(8) {
            let mut row = self.rows.take(&self.grid);
            self.row(&mut reading, &mut row, sb_row);
            let _ = to.send(row);
        }
    }

    /// Reads row `sb_row` of superblocks into `row`.
    pub(super) fn row(&self, reading: &mut Reading<'_>, row: &mut Row, sb_row: usize) {
        reading.row(row, sb_row);
        let tools = self.coded.counted.tools.lock();
        let mut tools = tools.unwrap_or_else(PoisonError::into_inner);
        tools.blocks(&self.h, &row.grid, self.scaled);
    }
}

/// A row of superblocks whose symbols are read: its blocks, and the coefficients of each tile
/// column's.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) grid: Grid,
    pub(crate) tapes: Vec<Tape>,
}

impl Row {
    /// Room for a row, the shape of `grid`, which holds one.
    fn like(grid: &Grid) -> Self {
        Self {
            grid: grid.clone(),
            tapes: vec![Tape::default(); grid.columns.len()],
        }
    }
}

/// The most rows kept that no frame needs: about as many as a frame of 1080 lines has.
const MOST_FREE: usize = 16;

/// Rows no frame needs any more, to read the next ones into: those of any frame, the one used last
/// first, as it is still in the processor's caches.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rows(Arc<Mutex<Vec<Row>>>);

impl Rows {
    /// A row the shape of `grid`, which holds one.
    pub(super) fn take(&self, grid: &Grid) -> Row {
        let free = self.0.lock().unwrap_or_else(PoisonError::into_inner).pop();
        // One of a shape no longer asked for goes.
        let free = free.filter(|row| row.grid.is_like(grid));
        free.unwrap_or_else(|| Row::like(grid))
    }

    /// Takes a row back.
    pub(super) fn give(&self, row: Row) {
        let mut free = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if free.len() < MOST_FREE {
            free.push(row);
        }
    }
}

/// The tiles of a frame being read, a row of superblocks at a time.
pub(crate) struct Reading<'a> {
    coded: &'a Coded,
    f: FrameCtx<'a>,
    columns: Vec<Side<'a>>,
    counts: Box<Counts>,
}

impl Reading<'_> {
    /// Reads the row `sb_row` of superblocks, which follows the one read last, into `row`, and
    /// hands on its motion vectors.
    pub(super) fn row(&mut self, row: &mut Row, sb_row: usize) {
        let Row { grid, tapes } = row;
        let rows_log2 = u32::from(self.f.hdr.tile_rows_log2);
        let rows = (sb_row * 8, ((sb_row + 1) * 8).min(grid.rows));
        // The tiles that start here.
        let offset = |tile_row: usize| tile_offset(tile_row, grid.rows, rows_log2);
        let start = (0..1 << rows_log2).find(|&t| offset(t) == rows.0 && offset(t + 1) > rows.0);
        if let Some(tile_row) = start {
            self.end_tiles();
            let tiles = self.coded.tiles.chunks(self.columns.len().max(1));
            let tiles = tiles.skip(tile_row).flatten();
            for (side, tile) in self.columns.iter_mut().zip(tiles) {
                side.d = tile.as_deref().and_then(|tile| BoolDecoder::new(tile).ok());
            }
        }
        let columns = grid.columns.iter_mut().zip(tapes).zip(&mut self.columns);
        for ((cells, tape), side) in columns {
            tape.clear();
            cells.start_row(sb_row, &mut side.last);
            let Some(d) = side.d.take() else {
                continue;
            };
            let mut tile = Tile {
                f: &self.f,
                d,
                cells,
                counts: &mut self.counts,
                tape,
                above: &mut side.above,
                left: Left::default(),
                b: Block::default(),
                cache: &mut side.cache,
            };
            tile.row(rows.0);
            side.d = Some(tile.d);
            cells.keep_last(&mut side.last);
        }
        self.coded.motion.give(sb_row, grid);
    }

    /// Counts the tiles read to their end whose symbols ran past their data.
    fn end_tiles(&mut self) {
        let ended = self.columns.iter_mut().filter_map(|side| side.d.take());
        let past = ended.filter(BoolDecoder::is_past).count() as u64;
        self.coded
            .counted
            .overrun
            .fetch_add(past, Ordering::Relaxed);
    }
}

impl Drop for Reading<'_> {
    /// The end of the frame's last tiles; and no frame waits for motion vectors that didn't come,
    /// however the reading ended.
    fn drop(&mut self) {
        self.end_tiles();
        self.coded.motion.finish();
    }
}
