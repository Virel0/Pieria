//! A frame being encoded: its source and reconstructed planes, what each 4 × 4 block of it was
//! coded with, and the `BlockDecoded` flags of the superblock in hand, kept exactly as a
//! decoder keeps them, since intra prediction reads all three.

use crate::plane::Plane;

/// A superblock's side in 4 × 4 blocks (`use_128x128_superblock` is 0).
pub(crate) const SB4: usize = 16;

/// A motion vector, row then column, in eighths of a luma sample (`Mv[ 0 ]`).
pub(crate) type Mv = [i32; 2];

/// `allow_high_precision_mv` of every inter frame: motion vectors are in quarter samples.
pub(crate) const ALLOW_HIGH_PRECISION_MV: bool = false;

/// The inter modes (6.10.22's `YMode` values past the intra modes).
pub(crate) mod inter_mode {
    /// `NEARESTMV`: the first candidate of the motion vector stack.
    pub(crate) const NEARESTMV: u8 = 14;
    /// `NEARMV`: a later candidate.
    pub(crate) const NEARMV: u8 = 15;
    /// `GLOBALMV`: the global motion, here always none.
    pub(crate) const GLOBALMV: u8 = 16;
    /// `NEWMV`: a candidate plus a coded difference.
    pub(crate) const NEWMV: u8 = 17;
    /// Not a mode a stream holds: whichever mode codes the block's vector with the motion
    /// vector stack it has when it is written, for a search that doesn't build the stack.
    pub(crate) const ANY: u8 = 255;
}

/// How an inter block predicts: from `LAST_FRAME`, one motion vector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Inter {
    /// `YMode`, one of [`inter_mode`].
    pub(crate) mode: u8,
    /// `RefMvIdx`: the stack entry `NEARMV` and `NEWMV` start from.
    pub(crate) ref_mv_idx: usize,
    /// `Mv[ 0 ]`.
    pub(crate) mv: Mv,
}

/// The coding decisions of one block: a square of `4 << bsl` luma samples at 4 × 4 block row
/// `r`, column `c`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Block {
    /// `MiRow`.
    pub(crate) r: usize,
    /// `MiCol`.
    pub(crate) c: usize,
    /// `Mi_Width_Log2[ MiSize ]`: 1 for 8 × 8 up to 4 for 64 × 64.
    pub(crate) bsl: u32,
    /// `YMode`: an intra mode, or the inter mode of an inter block.
    pub(crate) y_mode: u8,
    /// `UVMode` of an intra block.
    pub(crate) uv_mode: u8,
    /// The luma transform type.
    pub(crate) tx_type: u8,
    /// `skip`: no plane has a coefficient.
    pub(crate) skip: bool,
    /// The quantized coefficients of each plane's one transform block, by rows.
    pub(crate) levels: [Vec<i32>; 3],
    /// The prediction of an inter block; none for an intra block.
    pub(crate) inter: Option<Inter>,
}

/// A partition of a square: one block, four quarters, or nothing (outside the frame).
#[derive(Debug, Clone)]
pub(crate) enum Node {
    /// `PARTITION_NONE`.
    Block(Box<Block>),
    /// `PARTITION_SPLIT`, the quarters in decoding order.
    Split(Box<[Node; 4]>),
    /// A square that starts past the frame's last row or column.
    Outside,
}

/// What one 4 × 4 block was coded with: `MiSizes`, `YModes`, `Skips`, `IsInters` (with
/// `RefFrames[ 0 ]` `LAST_FRAME` for an inter block, `INTRA_FRAME` otherwise, and
/// `RefFrames[ 1 ]` always `NONE`), `Mvs[ 0 ]`, and whether it has been coded yet in this
/// frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// `Mi_Width_Log2[ MiSizes[ r ][ c ] ]` (square blocks only).
    pub(crate) size: u8,
    /// `YModes[ r ][ c ]`.
    pub(crate) y_mode: u8,
    /// `Skips[ r ][ c ]`.
    pub(crate) skip: bool,
    /// `IsInters[ r ][ c ]`.
    pub(crate) inter: bool,
    /// `Mvs[ r ][ c ][ 0 ]`, of an inter block.
    pub(crate) mv: Mv,
    /// Whether the block was coded before the one in hand (`RefFrames[ r ][ c ][ 0 ]` "has been
    /// written for this frame").
    pub(crate) written: bool,
}

/// A tile's bounds in 4 × 4 blocks: `MiRowStart`, `MiRowEnd`, `MiColStart` and `MiColEnd`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TileRect {
    /// `MiRowStart`.
    pub(crate) row_start: usize,
    /// `MiRowEnd`.
    pub(crate) row_end: usize,
    /// `MiColStart`.
    pub(crate) col_start: usize,
    /// `MiColEnd`.
    pub(crate) col_end: usize,
}

impl TileRect {
    /// The whole frame of `cols` × `rows` 4 × 4 blocks as one tile.
    pub(crate) fn whole(cols: usize, rows: usize) -> Self {
        Self {
            row_start: 0,
            row_end: rows,
            col_start: 0,
            col_end: cols,
        }
    }

    /// `is_inside( r, c )`: whether the 4 × 4 block at `r`, `c` lies in the tile.
    pub(crate) fn inside(&self, r: isize, c: isize) -> bool {
        let within = |v: isize, from: usize, to: usize| v >= from as isize && v < to as isize;
        within(r, self.row_start, self.row_end) && within(c, self.col_start, self.col_end)
    }
}

/// What the blocks decoded so far were coded with, per 4 × 4 block, over a frame or one tile
/// of it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid {
    /// `MiCols` and `MiRows` of the frame.
    cols: usize,
    rows: usize,
    /// The first column and row held, and how many of each.
    col0: usize,
    row0: usize,
    width: usize,
    height: usize,
    entries: Vec<Entry>,
}

impl Grid {
    /// An empty grid of `cols` × `rows` 4 × 4 blocks.
    pub(crate) fn new(cols: usize, rows: usize) -> Self {
        Self::of_tile(cols, rows, TileRect::whole(cols, rows))
    }

    /// An empty grid holding the blocks of `tile` of a frame of `cols` × `rows`.
    pub(crate) fn of_tile(cols: usize, rows: usize, tile: TileRect) -> Self {
        let (width, height) = (tile.col_end - tile.col_start, tile.row_end - tile.row_start);
        Self {
            cols,
            rows,
            col0: tile.col_start,
            row0: tile.row_start,
            width,
            height,
            entries: vec![Entry::default(); width * height],
        }
    }

    /// The grid emptied, if it is one of a whole frame of `cols` × `rows` 4 × 4 blocks.
    pub(crate) fn emptied(mut self, cols: usize, rows: usize) -> Option<Self> {
        let whole = (self.cols, self.rows, self.col0, self.row0) == (cols, rows, 0, 0)
            && (self.width, self.height) == (cols, rows);
        self.entries.fill(Entry::default());
        whole.then_some(self)
    }

    /// `MiCols` and `MiRows`.
    pub(crate) fn dims(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Where the entry at `r`, `c` is held, if it is.
    fn index(&self, r: usize, c: usize) -> Option<usize> {
        let (r, c) = (r.checked_sub(self.row0)?, c.checked_sub(self.col0)?);
        (r < self.height && c < self.width).then_some(r * self.width + c)
    }

    /// The entry at `r`, `c`; an empty one outside what the grid holds.
    pub(crate) fn entry(&self, r: usize, c: usize) -> Entry {
        self.index(r, c)
            .and_then(|i| self.entries.get(i))
            .copied()
            .unwrap_or_default()
    }

    /// `Mi_Width_Log2[ MiSizes[ r ][ c ] ]` (square blocks only).
    pub(crate) fn size(&self, r: usize, c: usize) -> u8 {
        self.entry(r, c).size
    }

    /// `YModes[ r ][ c ]`.
    pub(crate) fn y_mode(&self, r: usize, c: usize) -> u8 {
        self.entry(r, c).y_mode
    }

    /// `Skips[ r ][ c ]`.
    pub(crate) fn skip(&self, r: usize, c: usize) -> bool {
        self.entry(r, c).skip
    }

    /// Records `block` over the 4 × 4 blocks it covers inside the frame.
    pub(crate) fn store(&mut self, block: &Block) {
        let entry = Entry {
            size: block.bsl as u8,
            y_mode: block.y_mode,
            skip: block.skip,
            inter: block.inter.is_some(),
            mv: block.inter.map_or([0, 0], |i| i.mv),
            written: true,
        };
        self.fill(block.r, block.c, 1 << block.bsl, entry);
    }

    /// The rows and columns of the square of `n` 4 × 4 blocks at `r`, `c` that the grid
    /// holds.
    fn square(
        &self,
        r: usize,
        c: usize,
        n: usize,
    ) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let rows = r.max(self.row0)..(r + n).min(self.row0 + self.height);
        let cols = c.max(self.col0)..(c + n).min(self.col0 + self.width);
        (rows, cols)
    }

    /// Sets the square of `n` 4 × 4 blocks at `r`, `c` (inside the frame) to `entry`.
    pub(crate) fn fill(&mut self, r: usize, c: usize, n: usize, entry: Entry) {
        let (rows, cols) = self.square(r, c, n);
        for r in rows {
            for c in cols.clone() {
                if let Some(e) = self.index(r, c).and_then(|i| self.entries.get_mut(i)) {
                    *e = entry;
                }
            }
        }
    }

    /// The entries of the square of `n` 4 × 4 blocks at `r`, `c`, to put back later.
    pub(crate) fn save(&self, r: usize, c: usize, n: usize) -> Vec<Entry> {
        let (rows, cols) = self.square(r, c, n);
        let mut out = Vec::with_capacity(n * n);
        for r in rows {
            for c in cols.clone() {
                out.push(self.entry(r, c));
            }
        }
        out
    }

    /// Puts back what [`Grid::save`] took for the same square.
    pub(crate) fn restore(&mut self, r: usize, c: usize, n: usize, saved: &[Entry]) {
        let (rows, cols) = self.square(r, c, n);
        let mut entries = saved.iter();
        for r in rows {
            for c in cols.clone() {
                if let (Some(&e), Some(d)) = (
                    entries.next(),
                    self.index(r, c).and_then(|i| self.entries.get_mut(i)),
                ) {
                    *d = e;
                }
            }
        }
    }

    /// Copies every entry `tile` holds from row `from` on into this grid.
    pub(crate) fn merge(&mut self, tile: &Grid, from: usize) {
        for (i, line) in tile.entries.chunks(tile.width.max(1)).enumerate() {
            let row = tile.row0 + i;
            let Some(start) = self.index(row, tile.col0).filter(|_| row >= from) else {
                continue;
            };
            if let Some(dst) = self.entries.get_mut(start..start + line.len()) {
                dst.copy_from_slice(line);
            }
        }
    }
}

/// `BlockDecoded[ plane ][ y ][ x ]` for `y` and `x` from -1 to 16, of the superblock in hand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Decoded([[[bool; SB4 + 2]; SB4 + 2]; 3]);

impl Default for Decoded {
    fn default() -> Self {
        Self([[[false; SB4 + 2]; SB4 + 2]; 3])
    }
}

impl Decoded {
    /// The flag at `y`, `x` of `plane`; false outside the array.
    pub(crate) fn get(&self, plane: usize, y: isize, x: isize) -> bool {
        let (Ok(y), Ok(x)) = (usize::try_from(y + 1), usize::try_from(x + 1)) else {
            return false;
        };
        self.0
            .get(plane)
            .and_then(|p| p.get(y))
            .and_then(|row| row.get(x))
            .copied()
            .unwrap_or(false)
    }

    /// Sets the flag at `y`, `x` of `plane` to `value`.
    pub(crate) fn set(&mut self, plane: usize, y: isize, x: isize, value: bool) {
        let (Ok(y), Ok(x)) = (usize::try_from(y + 1), usize::try_from(x + 1)) else {
            return;
        };
        if let Some(flag) = self
            .0
            .get_mut(plane)
            .and_then(|p| p.get_mut(y))
            .and_then(|row| row.get_mut(x))
        {
            *flag = value;
        }
    }

    /// `clear_block_decoded_flags( r, c, sbSize4 )` (5.11.3) for the superblock at `r`, `c`
    /// of `tile`, 4:2:0.
    pub(crate) fn clear(&mut self, r: usize, c: usize, tile: TileRect) {
        for plane in 0..3 {
            let sub = usize::from(plane > 0);
            let width4 = ((tile.col_end - c) >> sub) as isize;
            let height4 = ((tile.row_end - r) >> sub) as isize;
            let last = (SB4 >> sub) as isize;
            for y in -1..=last {
                for x in -1..=last {
                    let value = (y < 0 && x < width4) || (x < 0 && y < height4);
                    self.set(plane, y, x, value);
                }
            }
            self.set(plane, last, -1, false);
        }
    }
}

/// The source and reconstruction of a frame, and its coding state so far.
#[derive(Debug, Clone)]
pub(crate) struct FrameState {
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
    /// `base_q_idx`.
    pub(crate) qindex: u8,
    /// The frame's size in luma samples.
    pub(crate) width: usize,
    /// See `width`.
    pub(crate) height: usize,
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
    /// The pictures to code, extended past their edges by repeating the last sample.
    pub(crate) source: [Plane; 3],
    /// `CurrFrame`.
    pub(crate) recon: [Plane; 3],
    /// What each 4 × 4 block was coded with.
    pub(crate) grid: Grid,
}

impl FrameState {
    /// The width and height of the luma plane extended to whole superblocks.
    pub(crate) fn padded(&self) -> (usize, usize) {
        let whole = |blocks: usize| blocks.div_ceil(SB4) * 64;
        (whole(self.mi_cols), whole(self.mi_rows))
    }

    /// The visible size of `plane`: the frame's, or half of it rounded up for chroma.
    pub(crate) fn visible(&self, plane: usize) -> (usize, usize) {
        if plane == 0 {
            (self.width, self.height)
        } else {
            (self.width.div_ceil(2), self.height.div_ceil(2))
        }
    }
}

/// One tile's part of a frame being encoded: the frame's source, and the tile's own
/// reconstruction, grid and `BlockDecoded` flags, which no block outside the tile reads.
#[derive(Debug)]
pub(crate) struct TileState<'a> {
    /// `BitDepth`.
    pub(crate) bit_depth: u8,
    /// `base_q_idx`.
    pub(crate) qindex: u8,
    /// The frame's size in luma samples.
    pub(crate) width: usize,
    /// See `width`.
    pub(crate) height: usize,
    /// `MiCols`.
    pub(crate) mi_cols: usize,
    /// `MiRows`.
    pub(crate) mi_rows: usize,
    /// The frame's pictures, extended past their edges.
    pub(crate) source: &'a [Plane; 3],
    /// `CurrFrame` over the tile's superblocks.
    pub(crate) recon: [Plane; 3],
    /// What each 4 × 4 block of the tile was coded with.
    pub(crate) grid: Grid,
    /// `BlockDecoded`.
    pub(crate) decoded: Decoded,
    /// The tile's bounds.
    pub(crate) tile: TileRect,
}

impl TileState<'_> {
    /// The visible size of `plane`: the frame's, or half of it rounded up for chroma.
    pub(crate) fn visible(&self, plane: usize) -> (usize, usize) {
        if plane == 0 {
            (self.width, self.height)
        } else {
            (self.width.div_ceil(2), self.height.div_ceil(2))
        }
    }
}

/// How many 4 × 4 rows above a superblock row its search reads: the motion vector stack scans
/// up to 5 rows up (7.10.2.2).
pub(crate) const ROWS_ABOVE: usize = 5;

impl FrameState {
    /// The state a search of the superblock row at 4 × 4 block row `r` of `tile` starts from:
    /// its band of the reconstruction and grid, empty, with room above for the sample row and
    /// the [`ROWS_ABOVE`] grid rows it reads of the row before (in the tile), which the search
    /// copies in as they are finished.
    pub(crate) fn band(&self, tile: TileRect, r: usize) -> TileState<'_> {
        let x0 = tile.col_start * 4;
        // Up to the next whole superblock, which the planes hold.
        let w = tile.col_end.div_ceil(SB4) * 64 - x0;
        let above = usize::from(r > tile.row_start);
        let rows = TileRect {
            row_start: r.saturating_sub(ROWS_ABOVE).max(tile.row_start),
            row_end: (r + SB4).min(tile.row_end),
            ..tile
        };
        TileState {
            bit_depth: self.bit_depth,
            qindex: self.qindex,
            width: self.width,
            height: self.height,
            mi_cols: self.mi_cols,
            mi_rows: self.mi_rows,
            source: &self.source,
            recon: std::array::from_fn(|plane| {
                let sub = usize::from(plane > 0);
                let y0 = ((r * 4) >> sub) - above;
                Plane::window(x0 >> sub, y0, w >> sub, (64 >> sub) + above)
            }),
            grid: Grid::of_tile(self.mi_cols, self.mi_rows, rows),
            decoded: Decoded::default(),
            tile,
        }
    }

    /// The state a search of the superblock at `r`, `c` of `tile` alone starts from: its own
    /// 64 × 64 samples of the reconstruction and its part of the grid, empty, for a search
    /// that reads nothing of the superblocks around it.
    pub(crate) fn cell(&self, tile: TileRect, r: usize, c: usize) -> TileState<'_> {
        let own = TileRect {
            row_start: r,
            row_end: (r + SB4).min(tile.row_end),
            col_start: c,
            col_end: (c + SB4).min(tile.col_end),
        };
        TileState {
            bit_depth: self.bit_depth,
            qindex: self.qindex,
            width: self.width,
            height: self.height,
            mi_cols: self.mi_cols,
            mi_rows: self.mi_rows,
            source: &self.source,
            recon: std::array::from_fn(|plane| {
                let sub = usize::from(plane > 0);
                Plane::window((c * 4) >> sub, (r * 4) >> sub, 64 >> sub, 64 >> sub)
            }),
            grid: Grid::of_tile(self.mi_cols, self.mi_rows, own),
            decoded: Decoded::default(),
            tile,
        }
    }

    /// Puts the band of a searched superblock row at 4 × 4 block row `r` into the frame's
    /// reconstruction and grid, without the rows above it that it held.
    pub(crate) fn merge(&mut self, r: usize, recon: &[Plane; 3], grid: &Grid) {
        for (plane, (dst, src)) in self.recon.iter_mut().zip(recon).enumerate() {
            src.copy_into(dst, (r * 4) >> usize::from(plane > 0));
        }
        self.grid.merge(grid, r);
    }
}
